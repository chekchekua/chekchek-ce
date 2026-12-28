//! Table 2.2 of Д1 and line 15. The module handles the part of a registered adjustment that line 15
//! already took ([`rest_after_line15`]), and changes of the nomenclature of advances to suppliers
//! that have no registered adjustment from the supplier
//! (`vat_return::queries::declaration::nomenclature`). For such a change, графа 3.1 is the month of
//! the tax invoice on the advance and графа 3.4 the month of the receipt; the VAT goes with «−»
//! into the column of that invoice's rate, and графа 4 stays empty (the compensation did not
//! change).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::vat::VatRate;

use super::d1::{AdjustmentRow, AdjustmentRows, ByRate};
use super::j0200126::ipn_of;
use crate::vat_return::queries::declaration::line15::ReturnCredit;

/// Adds to the rows of line 15 in table 2.2 the rows for the nomenclature changes of the months in
/// `returns` (the line 15 of each month, with the month's last day).
pub(super) fn add(
    ctx: &ReadCtx<'_>,
    returns: &[(Date, ReturnCredit)],
    rows: &mut AdjustmentRows,
) -> Result<()> {
    for (last_day, r) in returns {
        if r.nomenclature.is_empty() {
            continue;
        }
        let ipn = ipn_of(ctx, r.key.counterparty)?;
        for d in &r.nomenclature {
            let row = AdjustmentRow {
                ipn: ipn.clone(),
                invoice: Some(d.invoice),
                assets: false,
                corrected: Period::of(d.date.min(*last_day)),
            };
            let sums = rows.entry(row).or_default();
            // Picks the column by the rate of the tax invoice on the advance. A decrease is always
            // at a rate with VAT; 20 % goes to графа 5, and so do the other rates, for which the
            // form has no column.
            match d.rate {
                VatRate::Seven => sums.vat7 -= d.vat,
                VatRate::Fourteen => sums.vat14 -= d.vat,
                VatRate::Twenty
                | VatRate::ZeroExport
                | VatRate::ZeroDomestic
                | VatRate::Exempt
                | VatRate::NonPayer
                | VatRate::NotObject => sums.vat20 -= d.vat,
            }
        }
    }
    Ok(())
}

/// Returns the part `sums` of a registered incoming adjustment that goes to line 14 when line 15 of
/// an earlier month already took `(base, vat)` of it: `None` if line 15 took all of it, otherwise
/// the remaining share. It compares absolute values, because a nomenclature change stores its rows
/// signed (+607,48 / −607,48) and its exclusion is negated.
pub(super) fn rest_after_line15(
    sums: ByRate,
    (taken_base, taken_vat): (Amount, Amount),
) -> Option<ByRate> {
    let vat = sums.vat();
    if taken_vat.abs() >= vat.abs() && taken_base.abs() >= sums.base.abs() {
        return None;
    }

    let keep = |a: Amount| {
        if vat.is_zero() {
            a
        } else {
            Amount::new(a.decimal() * (vat.abs() - taken_vat.abs()).decimal() / vat.abs().decimal())
        }
    };
    let base = if taken_base.is_negative() == sums.base.is_negative() {
        sums.base - taken_base
    } else {
        keep(sums.base)
    };
    Some(ByRate {
        base,
        vat20: keep(sums.vat20),
        vat7: keep(sums.vat7),
        vat14: keep(sums.vat14),
    })
}
