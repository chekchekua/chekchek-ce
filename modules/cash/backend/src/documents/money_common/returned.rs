//! The VAT of a payment made «на підставі» a receipt: the money given back contains the VAT that the
//! money received did, so the income of a single tax payer falls by what the receipt added (ПКУ
//! п. 292.11 пп. 1, 5).

use module_sdk_ledger::cash::NatureRecord;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::RegisterRecord;
use module_sdk_ledger::vat::liability;

use crate::model::ops::{Direction, Op};

/// The money of a receipt in hryvnias.
pub(super) struct Received {
    amount: Amount,
    vat: Amount,
}

/// The receipt that `doc` gives back; `None` for a payment made on no receipt.
pub(super) fn receipt(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Received>> {
    let Some(basis) = doc.based_on else {
        return Ok(None);
    };
    let mut out: Option<Received> = None;
    for r in money(ctx, &basis, Direction::In)? {
        let sum = out.get_or_insert(Received {
            amount: Amount::ZERO,
            vat: Amount::ZERO,
        });
        sum.amount += r.gross_sale;
        sum.vat += r.vat;
    }
    Ok(out)
}

/// The VAT inside `uah` that `doc` gives back of its receipt, in proportion. The payments of one
/// receipt share its VAT without a kopeck lost: each takes what is due through it, less what is due
/// through the earlier ones.
pub(super) fn vat_given_back(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    op: Op,
    uah: Amount,
) -> Result<Amount> {
    if op.direction() != Direction::Out {
        return Ok(Amount::ZERO);
    }
    let (Some(basis), Some(received)) = (doc.based_on, receipt(ctx, doc)?) else {
        return Ok(Amount::ZERO);
    };
    if received.vat.is_zero() {
        return Ok(Amount::ZERO);
    }

    let mut before = Amount::ZERO;
    for other in ctx.documents_based_on(&basis)? {
        if other.id != doc.id && other.is_posted() && other.moment() < doc.moment() {
            for r in money(ctx, &other.id, Direction::Out)? {
                before += r.amount;
            }
        }
    }
    let through = |sum: Amount| liability::share(received.vat, sum, received.amount);
    Ok(through(before + uah) - through(before))
}

/// The money that `document` moved in `direction`.
fn money(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    document: &Id,
    direction: Direction,
) -> Result<Vec<NatureRecord>> {
    ctx.recorder_movements(document)?
        .iter()
        .filter(|m| m.register == NatureRecord::CODE && m.sign == direction.sign())
        .map(|m| NatureRecord::from_reg_row(&m.row))
        .collect()
}
