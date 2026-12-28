//! The income of a month from the assets found by inventory counts (Дт 69 Кт 745,
//! [`crate::domain::surplus`]). Nothing of it is stored: the income of a month is what is
//! recognised by its end less what was recognised by the end of the month before, both from the
//! documents «Оприбуткування лишків необоротних активів» and the depreciation in the ledger.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use super::state;
use crate::closing::depreciation::STEP_CODE;
use crate::documents::SURPLUS;
use crate::documents::asset_surplus::SurplusTables;
use crate::domain::surplus::Surplus;
use crate::model::AssetCard;
use crate::model::accounts::DEPRECIATION_ROOT;

/// The income of a month from one asset.
#[derive(Debug, Clone, PartialEq)]
pub struct SurplusIncome {
    pub card: AssetCard,
    pub amount: Amount,
}

/// The income of `period` from the surpluses received by its end. `accrued` holds the depreciation
/// the closing step accrues for the month: the ledger may hold it from a previous run, or not yet.
pub fn surplus_income(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    accrued: &BTreeMap<Ref<FixedAsset>, Amount>,
) -> Result<Vec<SurplusIncome>> {
    let before = period.prev();
    let mut out = Vec::new();
    for (asset, (received_on, value)) in received(ctx, org, period.last_day())? {
        let card = AssetCard::load(ctx, org, asset)?;
        let wear = Wear::of(ctx, org, &card, period)?;
        let own = match accrued.get(&asset) {
            Some(amount) => *amount,
            // The step does not depreciate the asset this month.
            None => Amount::ZERO,
        };
        let now = surplus(
            ctx,
            org,
            &card,
            (value, wear.before + wear.others + own),
            period,
        )?;
        let was = if received_on <= before.last_day() {
            surplus(ctx, org, &card, (value, wear.before), before)?.income()
        } else {
            Amount::ZERO
        };
        let amount = now.income() - was;
        if !amount.is_zero() {
            out.push(SurplusIncome { card, amount });
        }
    }
    out.sort_by_cached_key(|i| (i.card.inventory_number.clone(), i.card.id));
    Ok(out)
}

/// The assets received as surpluses through `to`: the date and the fair value.
fn received(
    ctx: &ReadCtx<'_>,
    org: &Id,
    to: Date,
) -> Result<BTreeMap<Ref<FixedAsset>, (Date, Amount)>> {
    let mut out = BTreeMap::new();
    for doc in ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![SURPLUS.to_string()]),
        to: Some(to),
        status: Some(DocStatus::Posted),
        ..DocFilter::default()
    })? {
        for row in doc.table(SurplusTables::F.assets)? {
            out.insert(row.asset, (doc.date, row.fair_value));
        }
    }
    Ok(out)
}

/// The surplus at the end of `period`, with its depreciation accrued by then.
fn surplus(
    ctx: &ReadCtx<'_>,
    org: &Id,
    card: &AssetCard,
    (value, accrued): (Amount, Amount),
    period: Period,
) -> Result<Surplus> {
    let usage = state::usage(
        ctx,
        org,
        card.id,
        MomentBound::end_of_day(period.last_day()),
    )?;
    Ok(Surplus {
        value,
        cost: match usage.commissioned_by {
            Some(doc) => initial_cost(ctx, card, &doc)?,
            None => Amount::ZERO,
        },
        accrued,
        disposed: usage.disposed.is_some(),
    })
}

/// The initial cost the commissioning `doc` put the asset into use at.
fn initial_cost(ctx: &ReadCtx<'_>, card: &AssetCard, doc: &Id) -> Result<Amount> {
    let id = card.id.to_string();
    Ok(ctx
        .recorder_entries(doc)?
        .iter()
        .filter(|e| {
            e.entry.dr == card.account.code() && e.entry.dr_sub[0].as_deref() == Some(id.as_str())
        })
        .map(|e| e.entry.amount)
        .sum())
}

/// The wear of an asset in the ledger that brings the income: the depreciation and an impairment
/// loss (Дт 972). The norm says nothing of the deferred income of a lost part, so provisionally its
/// income comes with the loss, and account 69 stays equal to the carrying amount.
struct Wear {
    /// Accrued before the month.
    before: Amount,
    /// Accrued in the month by documents: the commissioning of a low-value asset, the disposal.
    others: Amount,
}

impl Wear {
    fn of(ctx: &ReadCtx<'_>, org: &Id, card: &AssetCard, period: Period) -> Result<Wear> {
        let id = card.id.to_string();
        let mut wear = Wear {
            before: Amount::ZERO,
            others: Amount::ZERO,
        };
        for e in ctx.gl_entries(&EntryQuery {
            org: Some(*org),
            to: Some(period.last_day()),
            cr: Some(DEPRECIATION_ROOT.to_string()),
            sub_filter: [Some(id.clone()), None, None],
            ..Default::default()
        })? {
            let g = &e.entry;
            // A revaluation of the depreciation is not an accrual (НП(С)БО 7 п. 16–18).
            let accrual = g.cr_sub[0].as_deref() == Some(id.as_str())
                && !g.dr.starts_with(DEPRECIATION_ROOT.code())
                && !g.dr.starts_with(acc::REVALUATION_CAPITAL.code());
            if !accrual {
                continue;
            }
            if e.moment.date < period.first_day() {
                wear.before += g.amount;
            } else if e.source.as_str() != STEP_CODE {
                wear.others += g.amount;
            }
        }
        Ok(wear)
    }
}
