//! Reads the costing state of a key of any valued register from the stored events, without writing.
//! It replays them as the calculator `inventory.costing` does and is used where the module shows a
//! cost before posting: the operative estimate of issues (the port
//! `module_sdk_ledger::stock::CostingProvider`, `ports/costing.rs`), the estimate of a write-down
//! to net realisable value and the balance by batch.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use module_sdk_ledger::stock::late_costs::late_costs;
use module_sdk_ledger::stock::{ItemMethods, OpenShortage};
use module_sdk_ledger::stock::{store, store::Layouts};
use module_sdk_ledger::typed::AnyDocRef;

use super::{costing_checkpoints as checkpoints, costing_events};
use crate::domain::costing::{
    CostState, EventKind, RequestKind, StockKey, apply_event, request_kind,
};
use crate::model::policy::MethodCache;

/// Cost of a customer return request: its share of what the sale `of` has written off for the item
/// so far, together with the purchase costs of the sold goods entered before the return
/// ([`late_costs`]). The return document shows the same cost before it is posted.
pub(crate) fn return_cost(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    layouts: &Layouts,
    req: &StoredCostingRequest,
    of: &Id,
    unwritten: &Unwritten,
) -> Result<Option<Amount>> {
    let (qty, amount) = store::issued_cost(
        ctx,
        layouts,
        module_sdk_ledger::typed::AnyDocRef(*of),
        Ref::new(req.request.item),
        req.moment,
        &unwritten.lines,
    )?;
    let (qty, amount) = (qty + unwritten.qty, amount + unwritten.amount);
    if !qty.is_positive() {
        return Ok(None);
    }
    let late = late_costs(ctx, AnyDocRef(*of), Ref::new(req.request.item), req.moment)?;
    Ok(Some(req.request.qty.share_of(qty, amount + late)))
}

/// Sale lines whose rows a costing pass is holding and has not written yet (an issue with an open
/// shortage is written once, at the end of the pass, `CostingRun::flush`). What they wrote off
/// before the return is read from the pass, not from the stale stored rows.
#[derive(Debug, Clone, Default)]
pub(crate) struct Unwritten {
    pub lines: Vec<i64>,
    pub qty: Qty,
    pub amount: Amount,
}

/// Costing state of a key just before `at`, ignoring the document `exclude` (read-only).
pub fn state_before(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    key: &StockKey,
    at: Moment,
    exclude: Option<&AnyDocRef>,
) -> Result<CostState> {
    let layouts = Layouts::of(ctx.app())?;
    let mut methods = MethodCache::new(*org);
    // A checkpoint after the stored moment of the excluded document includes that document:
    // such a checkpoint is not used.
    let excluded_at = match exclude {
        Some(doc) => ctx.document_opt(&doc.id())?.map(|d| d.moment()),
        None => None,
    };
    let (start, mut state) = match checkpoints::checkpoint_at_or_before(ctx, org, key, at)? {
        Some((m, s)) if excluded_at.is_none_or(|x| x >= m) => (Some(m), s),
        _ => (None, CostState::default()),
    };
    let events = costing_events::load_events(ctx, &layouts, org, key, start, Some(at), exclude)?;
    for ev in &events {
        let method = methods.get(ctx, Ref::new(key.item), ev.moment.date)?;
        let cost = match &ev.kind {
            EventKind::Request(req) => match request_kind(&req.request)? {
                RequestKind::ReturnOf(of) => {
                    return_cost(ctx, &layouts, req, &of, &Unwritten::default())?
                }
                RequestKind::Issue | RequestKind::Batch(_) | RequestKind::Revalue(_) => None,
            },
            EventKind::Input { .. }
            | EventKind::TransferIn { .. }
            | EventKind::Correction { .. } => None,
        };
        apply_event(&mut state, method, ev, cost)?;
    }
    Ok(state)
}

/// The open shortages of `key` just before `at` ([`OpenShortage`]): the issues that
/// took units beyond the stock and wait for a receipt to cover them.
pub fn open_shortages(
    ctx: &dyn PostingReads,
    org: &Id,
    key: &StockKey,
    at: Moment,
    exclude: Option<&AnyDocRef>,
) -> Result<Vec<OpenShortage>> {
    let state = state_before(ctx, org, key, at, exclude)?;
    Ok(state
        .short
        .iter()
        .filter_map(|s| {
            s.issue.map(|i| OpenShortage {
                document: i.recorder,
                moment: i.moment,
                qty: s.qty,
            })
        })
        .collect())
}

/// Estimated cost of issues `(key, qty)` made one after another at `at` (the operative cost a
/// document shows before posting). Lines with a non-positive quantity cost nothing.
pub fn preview_issues(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    at: Moment,
    lines: &[(StockKey, Qty)],
    exclude: Option<&AnyDocRef>,
) -> Result<Vec<Amount>> {
    let methods = ItemMethods::on(ctx, org, at.date)?;
    let mut states: HashMap<StockKey, CostState> = HashMap::new();
    let mut out = Vec::with_capacity(lines.len());
    for (key, qty) in lines {
        if !qty.is_positive() {
            out.push(Amount::ZERO);
            continue;
        }
        let state = match states.entry(key.clone()) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(state_before(ctx, org, key, at, exclude)?),
        };
        out.push(
            state
                .issue(methods.of_item(ctx, Ref::new(key.item))?, *qty, None)
                .iter()
                .map(|p| p.amount)
                .sum(),
        );
    }
    Ok(out)
}

/// Estimated cost of issues of `lines` made one after another at `at` that take the units of
/// `batch` first, as a request with the batch does (`module_sdk_ledger::stock::BATCH`): the return
/// of the goods of a receipt. Under the average method it is the cost of [`preview_issues`].
pub(crate) fn preview_batch_issues(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    at: Moment,
    batch: &str,
    lines: &[(StockKey, Qty)],
    exclude: Option<&AnyDocRef>,
) -> Result<Vec<Amount>> {
    let methods = ItemMethods::on(ctx, org, at.date)?;
    let mut states: HashMap<StockKey, CostState> = HashMap::new();
    let mut out = Vec::with_capacity(lines.len());
    for (key, qty) in lines {
        let state = match states.entry(key.clone()) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(state_before(ctx, org, key, at, exclude)?),
        };
        out.push(if qty.is_positive() {
            let method = methods.of_item(ctx, Ref::new(key.item))?;
            let taken = state.issue_batch(method, *qty, batch, None);
            taken.iter().map(|p| p.amount).sum()
        } else {
            Amount::ZERO
        });
    }
    Ok(out)
}
