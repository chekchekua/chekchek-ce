//! «Коригування надходження» with the mark «Різниця курсу еквівалента ціни»: the difference between
//! the receipt and the payment of a purchase whose price is fixed in the equivalent of a foreign
//! currency ([`crate::documents::common::equivalent`]), the mirror of the same mark of
//! «Коригування реалізації». We pay at the rate of the day of the payment, and the debt grows or
//! falls by the difference: Дт 949 Кт 631 (the rate rose) or Дт 631 Кт 719 (it fell).
//!
//! It is neither a discount nor a rise of the price of the supplier: the first cost of the goods
//! stays as it was received, at the rate of the receipt. The VAT of the difference is a change of
//! the compensation (п. 192.1 ПКУ): the supplier's adjustment dated by the payment, as for any
//! other adjustment of a receipt.

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::vat::VatRates;
use std::collections::{BTreeMap, BTreeSet};

use super::receipt_lines::ReceiptLines;
use super::{H, R};
use crate::documents::codes::PURCHASE_ADJUSTMENT;
use crate::documents::common::equivalent::{Rates, currency_of, rate};
use crate::documents::common::{compute_line, doc_vat_mode};
use crate::documents::purchase_receipt::{PurchaseReceiptTables, ReceiptGoodsRow};

/// Whether the adjustment is the difference of the equivalent of the price.
pub(super) fn is_difference(header: &Row) -> Result<bool> {
    header.read_or_default(H.equivalent_difference)
}

/// The rates of the difference: those of the header, else the rates of the NBU on the dates of the
/// receipt and of the adjustment.
fn rates(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    receipt: &Document,
) -> Result<std::result::Result<Rates, FieldError>> {
    let Some(currency) = currency_of(ctx, doc.header.read(H.contract)?)? else {
        return Ok(Err(H.equivalent_difference.error(
            "У договорі надходження не вказано «Валюта еквівалента ціни»: різницю курсу визначають лише за договором у гривні з ціною в еквіваленті валюти",
        )));
    };
    let supply = match rate(
        ctx,
        &doc.header,
        H.equivalent_rate_receipt,
        currency,
        receipt.date,
    )? {
        Ok(rate) => rate,
        Err(e) => return Ok(Err(e)),
    };
    Ok(rate(
        ctx,
        &doc.header,
        H.equivalent_rate_payment,
        currency,
        doc.date,
    )?
    .map(|payment| Rates { supply, payment }))
}

/// What the difference makes of the prices of the receipt.
pub(super) struct Difference {
    /// The price after / the price before.
    pub factor: Exact,
    /// The payment is dearer than the receipt.
    pub raises: bool,
}

/// The difference of the draft `doc` (`None`: the rates or the paid amount are not known yet, the
/// commit names the field).
pub(super) fn difference(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    receipt: &Document,
) -> Result<Option<Difference>> {
    let Ok(rates) = rates(ctx, doc, receipt)? else {
        return Ok(None);
    };
    let paid = doc.header.read(H.equivalent_paid)?;
    let total = match paid {
        Some(_) => total_before(ctx, doc, receipt)?,
        None => Amount::ZERO,
    };
    if paid.is_some() && !total.is_positive() {
        return Ok(None);
    }
    Ok(rates.factor(paid, total).map(|factor| Difference {
        factor,
        raises: rates.raises(),
    }))
}

/// The amount of the goods of the receipt with VAT before the adjustment `doc`.
fn total_before(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    receipt: &Document,
) -> Result<Amount> {
    let mode = doc_vat_mode(ctx, receipt)?;
    let vat_rates = VatRates::on(ctx, doc.date)?;
    let lines = ReceiptLines::before(ctx, doc, receipt)?;
    let mut items: BTreeSet<Id> = BTreeSet::new();
    for row in doc.rows(super::GOODS) {
        items.extend(row.read(R.item)?.map(|item| item.id()));
    }
    let lines = items.iter().flat_map(|item| lines.of_item(*item));
    Ok(lines
        .map(|l| compute_line(&vat_rates, l.qty, l.price, &l.rate, mode).total)
        .sum())
}

/// The errors of a difference: the currency of the equivalent in the contract, the rates (known
/// and different), the paid amount, a receipt with services, and rows that are not the whole
/// receipt.
pub(super) fn check(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    receipt: &Document,
) -> Result<Vec<FieldError>> {
    let mut errors = Vec::new();
    match rates(ctx, doc, receipt)? {
        Err(e) => errors.push(e),
        Ok(r) if r.supply == r.payment => {
            errors.push(H.equivalent_rate_payment.error(
                "Курс оплати дорівнює курсу надходження: різниці немає, документ не потрібен",
            ))
        }
        Ok(_) => {}
    }
    if !receipt
        .rows(PurchaseReceiptTables::F.services.name())
        .is_empty()
    {
        errors.push(H.receipt.error(
            "У надходженні є послуги: різницю курсу за таким надходженням запишіть документом «Ручна операція»",
        ));
    }
    match doc.header.read(H.equivalent_paid)? {
        Some(paid) if !paid.is_positive() => errors.push(
            H.equivalent_paid
                .error("Сума оплати має бути більша за нуль"),
        ),
        Some(_) => {}
        None => {
            if let Some(earlier) = earlier_difference(ctx, doc, receipt)? {
                errors.push(H.equivalent_paid.error(format!(
                    "Різницю за частиною оплати вже враховано ({} від {}): вкажіть суму цієї оплати",
                    earlier.number,
                    module_sdk_ledger::format::date(earlier.date)
                )));
            }
        }
    }
    errors.extend(whole_receipt(ctx, doc, receipt)?);
    Ok(errors)
}

/// The posted difference of the same receipt before `doc`.
fn earlier_difference(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    receipt: &Document,
) -> Result<Option<Document>> {
    for other in ctx.documents_referring(&receipt.id, PURCHASE_ADJUSTMENT, H.receipt.name())? {
        if other.status == DocStatus::Posted
            && other.org == doc.org
            && other.id != doc.id
            && (other.date, other.seq) < (doc.date, doc.seq)
            && is_difference(&other.header)?
        {
            return Ok(Some(other));
        }
    }
    Ok(None)
}

/// The rate changes the whole debt of the receipt: every item of it is in the rows with its whole
/// quantity.
fn whole_receipt(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    receipt: &Document,
) -> Result<Option<FieldError>> {
    let goods = super::PurchaseAdjustmentTables::F.goods;
    let mut taken: std::collections::BTreeMap<Id, Qty> = BTreeMap::new();
    for row in doc.rows(super::GOODS) {
        if let (Some(item), Some(qty)) = (row.read(R.item)?, row.read(R.qty)?) {
            let sum = taken.entry(item.id()).or_insert(Qty::ZERO);
            *sum += qty;
        }
    }
    let lines = ReceiptLines::before(ctx, doc, receipt)?;
    for row in receipt.rows(super::GOODS) {
        let Some(item) = row.read(ReceiptGoodsRow::F.item)?.map(|i| i.id()) else {
            continue;
        };
        let received = lines.qty(item);
        if taken.get(&item) != Some(&received) {
            return Ok(Some(FieldError::new(
                goods.name(),
                format!(
                    "Курс змінює борг за всім надходженням: залиште «{}» з кількістю надходження ({})",
                    ctx.repr(&item.to_string())?,
                    module_sdk_ledger::format::qty(received)
                ),
            )));
        }
    }
    Ok(None)
}
