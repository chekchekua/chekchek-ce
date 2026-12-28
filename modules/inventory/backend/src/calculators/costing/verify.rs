//! Verifies the stored (incremental) cost of an organization against a full recalculation from
//! scratch made inside a rolled-back savepoint (`inventory.costing.check`); nothing is changed.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::NaiveDate;
use module_sdk_ledger::prelude::*;
use schemars::JsonSchema;
use serde::Serialize;

use super::run::{CostingRun, KeyOrder, Mode};
use crate::domain::costing::rows::{FormerRows, StoredRow};
use crate::domain::costing::{CostState, EntryRow, MovRow, StockKey};
use module_sdk_ledger::stock::{store, store::Layouts};

use crate::queries::costing_checkpoints as checkpoints;

/// Expected and actual values of a verification difference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "InventoryQtyAmount")]
pub struct QtyAmount {
    pub qty: Qty,
    pub amount: Amount,
}

/// What a [`CostingDiff`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, module_sdk_ledger::CodeEnum)]
pub enum CostingDiffKind {
    /// Derived movements/entries of a costing request.
    #[value(code = "cost")]
    Cost,
    /// A stored checkpoint state.
    #[value(code = "checkpoint")]
    Checkpoint,
}

/// A difference between the stored (incremental) result and the full recalculation.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "InventoryCostingDiff")]
pub struct CostingDiff {
    /// `cost`: derived movements/entries of a costing request; `checkpoint`: a stored checkpoint
    /// state.
    #[schemars(extend("enum" = <CostingDiffKind as module_sdk_ledger::codes::CodeEnum>::CODES))]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub doc_id: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_no: Option<i64>,
    pub date: NaiveDate,
    pub warehouse: Option<Id>,
    #[serde(rename = "warehouse$")]
    pub warehouse_name: String,
    pub item: Option<Id>,
    #[serde(rename = "item$")]
    pub item_name: String,
    pub actual: Option<QtyAmount>,
    pub expected: Option<QtyAmount>,
    pub message: String,
}

/// Result of `inventory.costing.check`.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[schemars(rename = "InventoryVerifyReport")]
pub struct VerifyReport {
    pub ok: bool,
    pub diffs: Vec<CostingDiff>,
}

/// A request line: the document and the number of the line.
type LineRef = (Id, i64);

/// The derived rows of an organization by request line.
#[derive(Debug, Default)]
struct Snapshot {
    movements: BTreeMap<LineRef, Vec<MovRow>>,
    entries: BTreeMap<LineRef, Vec<EntryRow>>,
}

impl Snapshot {
    fn load(ctx: &ReadCtx<'_>, layouts: &Layouts, org: &Id) -> Result<Snapshot> {
        let mut s = Snapshot::default();
        for (k, m) in store::all_derived_movements(ctx, layouts, org)? {
            let row = StoredRow::read(m)?.row;
            s.movements.entry(k).or_default().push(row);
        }
        for (k, e) in store::all_derived_entries(ctx, org)? {
            s.entries.entry(k).or_default().push(e);
        }
        Ok(s)
    }

    fn same_line(&self, other: &Snapshot, line: LineRef) -> bool {
        self.movements.get(&line) == other.movements.get(&line)
            && self.entries.get(&line) == other.entries.get(&line)
    }

    fn lines(&self) -> impl Iterator<Item = LineRef> {
        self.movements.keys().chain(self.entries.keys()).copied()
    }
}

fn written_off(rows: Option<&Vec<MovRow>>) -> Option<QtyAmount> {
    let rows = rows?;
    let mut qty = Qty::ZERO;
    let mut amount = Amount::ZERO;
    for m in rows.iter().filter(|m| m.sign < 0) {
        qty += m.qty;
        amount += m.amount;
    }
    Some(QtyAmount { qty, amount })
}

/// A key's place as the accountant reads it: the warehouse, or the location values of another
/// valued register («ТОВ «Комісіонер», Договір комісії №К-15, COMMISSION»).
fn place_name(names: &module_sdk_ledger::Names<'_>, key: &StockKey) -> String {
    key.location
        .values()
        .iter()
        .map(|v| names.get(v))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Compares the stored derived rows and checkpoints of an organization with a full recalculation
/// from scratch made inside a rolled-back savepoint.
///
/// `tx` is the context of the calculator `inventory.costing` ([`DerivedTx`]). The use case
/// gets it through `WriteCtx::derived`, whose scope forbids a calculator to read the business date.
/// So a difference that has neither a write-off nor an entry to take a date from gets `today`,
/// which the caller reads before entering the scope.
pub fn verify(tx: &mut DerivedTx<'_, '_>, org: &Id, today: NaiveDate) -> Result<VerifyReport> {
    verify_in(tx, org, today, KeyOrder::Natural)
}

/// [`verify`] with the full recalculation processing the keys dirty from one moment in `order`:
/// [`KeyOrder::Reversed`] checks that the stored cost does not depend on the order of the keys.
pub fn verify_in(
    tx: &mut DerivedTx<'_, '_>,
    org: &Id,
    today: NaiveDate,
    order: KeyOrder,
) -> Result<VerifyReport> {
    let read = tx.read();
    let layouts = Layouts::of(read.app())?;
    let stored = Snapshot::load(&read, &layouts, org)?;
    let checkpoints = checkpoints::all_checkpoints(&read, &layouts, org)?;
    let mut probes: HashMap<StockKey, Vec<Moment>> = HashMap::new();
    for (key, at, _) in &checkpoints {
        probes.entry(key.clone()).or_default().push(*at);
    }
    let (full, states) = tx.probe(|c| recalculated(c, &layouts, *org, order, probes))?;

    let mut diffs = Vec::new();
    let lines: BTreeSet<LineRef> = stored.lines().chain(full.lines()).collect();
    for line in lines {
        diffs.extend(line_diff(&read, &layouts, line, &stored, &full, today)?);
    }
    for (key, at, state) in checkpoints {
        // saturate: a checkpoint the replay never reached is the empty state: a difference
        let expected = states.get(&(key.clone(), at)).cloned().unwrap_or_default();
        if expected != state {
            diffs.push(checkpoint_diff(&read, &key, at.date, &state, &expected)?);
        }
    }
    Ok(VerifyReport {
        ok: diffs.is_empty(),
        diffs,
    })
}

/// The rows of the organization with a way that an earlier version wrote in another form.
pub(super) fn former_rows(ctx: &ReadCtx<'_>, org: &Id) -> Result<FormerRows> {
    let layouts = Layouts::of(ctx.app())?;
    let mut former = FormerRows::new();
    for (line, m) in store::all_derived_movements(ctx, &layouts, org)? {
        let stored = StoredRow::read(m)?;
        if stored.is_former() {
            former.entry(line).or_default().push(stored);
        }
    }
    Ok(former)
}

/// [`former_rows`] of one document.
pub(super) fn former_rows_of(ctx: &ReadCtx<'_>, recorder: &Id) -> Result<FormerRows> {
    let layouts = Layouts::of(ctx.app())?;
    let mut former = FormerRows::new();
    for (line, m) in store::document_derived_movements(ctx, &layouts, recorder)? {
        let stored = StoredRow::read(m)?;
        if stored.is_former() {
            former.entry((*recorder, line)).or_default().push(stored);
        }
    }
    Ok(former)
}

/// The states of the keys at the moments of their checkpoints.
type ProbedStates = HashMap<(StockKey, Moment), CostState>;

/// The rows of a full recalculation in `order`, and the states of the keys at the `probes`.
fn recalculated(
    tx: &mut DerivedTx<'_, '_>,
    layouts: &Layouts,
    org: Id,
    order: KeyOrder,
    probes: HashMap<StockKey, Vec<Moment>>,
) -> Result<(Snapshot, ProbedStates)> {
    let read = tx.read();
    let Some(from) = store::earliest_moment(&read, layouts, &org)? else {
        return Ok((Snapshot::default(), HashMap::new()));
    };
    let keys = checkpoints::all_keys(&read, layouts, &org)?;
    for (recorder, line) in store::orphan_derived(&read, &org, from)? {
        tx.delete_movements(&recorder, Some(line))?;
        tx.delete_gl_entries(&recorder, Some(line))?;
    }

    let mut run = CostingRun::new(tx, org, Mode::Full)?;
    run.set_order(order);
    run.set_probes(probes);
    for key in keys {
        run.enqueue(key, from);
    }
    run.run()?;
    let states = run.take_probe_states();
    drop(run);
    Ok((Snapshot::load(&tx.read(), layouts, &org)?, states))
}

/// How the `stored` rows of a request line differ from the `full` recalculation; `None` if they do
/// not.
fn line_diff(
    read: &ReadCtx<'_>,
    layouts: &Layouts,
    line: LineRef,
    stored: &Snapshot,
    full: &Snapshot,
    today: NaiveDate,
) -> Result<Option<CostingDiff>> {
    if stored.same_line(full, line) {
        return Ok(None);
    }
    let (stored_rows, full_rows) = (stored.movements.get(&line), full.movements.get(&line));
    let (stored_entries, full_entries) = (stored.entries.get(&line), full.entries.get(&line));

    let issue = full_rows
        .or(stored_rows)
        .and_then(|rows| rows.iter().find(|m| m.sign < 0));
    let entry = full_entries.or(stored_entries).and_then(|e| e.first());
    let date = match (issue, entry) {
        (Some(issue), _) => issue.moment.date,
        (None, Some(entry)) => entry.moment.date,
        // Neither a write-off nor an entry dates it, so the business date is used.
        (None, None) => today,
    };
    let key = match issue {
        Some(issue) => layouts.key_of(issue)?,
        None => None,
    };
    let warehouse = match &key {
        Some(key) => key.warehouse()?,
        None => None,
    };
    let item = key.map(|k| k.item);

    let (recorder, line_no) = line;
    let document = read
        .document_title(&recorder)?
        .unwrap_or_else(|| recorder.to_string());
    let (actual, expected) = (written_off(stored_rows), written_off(full_rows));
    let names = read.names();
    Ok(Some(CostingDiff {
        kind: CostingDiffKind::Cost.code().into(),
        doc_id: Some(recorder),
        message: format!(
            "{document}, рядок {line_no}: {}",
            cost_difference(actual.as_ref(), expected.as_ref())
        ),
        document: Some(document),
        line_no: Some(line_no),
        date,
        warehouse,
        warehouse_name: names.opt(warehouse.map(|w| w.to_string()).as_deref()),
        item,
        item_name: names.opt(item.map(|i| i.to_string()).as_deref()),
        actual,
        expected,
    }))
}

fn cost_difference(actual: Option<&QtyAmount>, expected: Option<&QtyAmount>) -> String {
    match (actual, expected) {
        (Some(a), Some(e)) if a != e => format!(
            "списано {} од. на {} грн, за повним перерахунком — {} од. на {} грн",
            a.qty, a.amount, e.qty, e.amount
        ),
        (Some(_), Some(_)) => {
            "рухи за партіями або проводка відрізняються від повного перерахунку".to_string()
        }
        (None, Some(e)) => format!(
            "собівартість не розраховано (за повним перерахунком — {} од. на {} грн)",
            e.qty, e.amount
        ),
        (Some(a), None) => format!(
            "зайве списання {} од. на {} грн, якого немає за повним перерахунком",
            a.qty, a.amount
        ),
        (None, None) => "проводка собівартості відрізняється від повного перерахунку".to_string(),
    }
}

fn checkpoint_diff(
    read: &ReadCtx<'_>,
    key: &StockKey,
    date: NaiveDate,
    stored: &CostState,
    expected: &CostState,
) -> Result<CostingDiff> {
    let names = read.names();
    let warehouse_name = place_name(&names, key);
    let item_name = names.get(&key.item.to_string());
    let of = |state: &CostState| QtyAmount {
        qty: state.qty(),
        amount: state.amount(),
    };
    Ok(CostingDiff {
        kind: CostingDiffKind::Checkpoint.code().into(),
        doc_id: None,
        document: None,
        line_no: None,
        date,
        warehouse: key.warehouse()?,
        item: Some(key.item),
        actual: Some(of(stored)),
        expected: Some(of(expected)),
        message: format!(
            "Контрольна точка собівартості на {} ({warehouse_name}, {item_name}) не відповідає повному перерахунку",
            module_sdk_ledger::kernel::format_date_ua(date)
        ),
        warehouse_name,
        item_name,
    })
}
