//! The depreciation accrued within a range: the accounting entries (credit of 13x except the
//! opening balances, transfers and revaluations) and the tax accruals of `assets.tax_depreciation`.
//! Read by the report `assets.depreciation_sheet` and the tax differences of the profit tax.

use module_sdk_ledger::prelude::*;

use module_sdk_ledger::acc;

use crate::model::accounts::DEPRECIATION_ROOT;
use crate::registers::{TaxOp, TaxRecord};

/// Accounting depreciation entries in a range: the credit of 13x except opening balances (Dt 00),
/// transfers within 13x, the revaluation of the accumulated depreciation against equity (Dt 41x Ct
/// 13x, П(С)БО 7 п. 16–18) and an impairment loss (Dt 972 Ct 13x, п. 31). Neither of the last two is
/// accrued depreciation: п. 138.1 ПКУ names the loss apart from it (абз. 2 and абз. 3).
pub fn depreciation_entries(
    ctx: &dyn PostingReads,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Vec<StoredGlEntry>> {
    Ok(ctx
        .gl_entries(&EntryQuery {
            org: Some(*org),
            from: Some(from),
            to: Some(to),
            cr: Some(DEPRECIATION_ROOT.to_string()),
            ..Default::default()
        })?
        .into_iter()
        .filter(|e| {
            e.entry.dr != acc::OPENING_BALANCES.code()
                && !e.entry.dr.starts_with(DEPRECIATION_ROOT.code())
                && !e.entry.dr.starts_with(acc::REVALUATION_CAPITAL.code())
                && !e.entry.dr.starts_with(acc::IMPAIRMENT_LOSSES.code())
        })
        .collect())
}

/// Tax depreciation accruals in a range.
pub fn tax_accruals(
    ctx: &dyn PostingReads,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Vec<StoredMovement>> {
    ctx.movements(
        &MovementQuery::new(TaxRecord::CODE, *org)
            .filter(TaxRecord::filter(None, Some(TaxOp::Accrual)))
            .after(MomentBound::start_of_day(from))
            .through(MomentBound::end_of_day(to)),
    )
}
