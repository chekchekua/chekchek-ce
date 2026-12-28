//! An invoice for payment written before the registration as a VAT payer and paid after it.
//!
//! An invoice for payment is no supply. The money for it is an advance for the goods to come, a first
//! event of its own day (пп. «а» п. 187.1, п. 198.2 ПКУ), so the status of the parties is that of the
//! day of the payment. The rows of such an invoice have no VAT only because none was singled out when
//! it was written: the rate is that of the item ([`with_rates_of`]).
//!
//! When the goods of the invoice were supplied before the registration, that supply was the first
//! event, and the money settles its debt.
//!
//! Formerly such a payment was an advance without VAT: the months of a filed return keep it
//! ([`INVOICE_BEFORE_REGISTRATION`]).

use kernel::{Amount, Id};

use super::payment::{
    PaidSource, PaymentQuery, RowsVat, paid_base, payments_outside_first_event, resolve, rows_vat,
};
use super::supply::ItemRowView;
use super::treatment::{VAT_EXEMPT, VAT_NON_PAYER};
use crate::accounting::caps::Cap;
use crate::accounting::cash::DealView;
use crate::accounting::chart::acc::Item;
use crate::accounting::rule_start::{ChangedRule, GivenIn, acts_on};
use crate::accounting::settlements::Side;
use crate::accounting::settlements::allocation::documents_of;
use crate::document::Document;
use crate::error::Result;
use crate::fields::{Fields, Row};
use crate::posting::{BoundedReads, PostingReads};
use crate::typed::{Kind, Ref, TypedRow};

/// The payment of an invoice for payment written before the registration as a VAT payer charges the
/// VAT of the goods to come. Formerly it was an advance without VAT.
pub const INVOICE_BEFORE_REGISTRATION: ChangedRule = ChangedRule {
    code: "vat.invoice_before_registration",
    change: "оплата рахунка, виписаного до реєстрації платником ПДВ, – аванс зі ставками товарів рахунка",
    given_in: &[GivenIn::VatReturn],
};

/// The document `base` as the goods that the payment `q` pays for, with the status of the parties at
/// their supply. `None` when the money settles the debt of the contract instead.
pub(super) fn goods_paid(
    ctx: &dyn BoundedReads,
    q: &PaymentQuery<'_>,
    base: Document,
) -> Result<Option<(Document, RowsVat)>> {
    let then = q.rows_vat(ctx, base.date)?;
    let is_supply = |d: &Document| ctx.app().document_has(&d.doc_type, Cap::Supply(q.side));
    if then == RowsVat::Own || is_supply(&base) {
        return Ok(Some((base, then)));
    }

    let now = q.rows_vat(ctx, q.payment.date)?;
    let supplied = documents_of(ctx, &base, q.side, &q.payment.id)?
        .iter()
        .any(|d| is_supply(d) && q.before.includes(d.moment()));
    Ok(match (supplied, now) {
        (false, RowsVat::Own) if !acts(ctx, q.payment)? => Some((base, now)),
        (false, RowsVat::Own) => Some((
            with_rates_of(ctx, base, (q.side, q.counterparty), q.payment)?,
            now,
        )),
        (false, RowsVat::InPrice | RowsVat::NonPayer) => Some((base, now)),
        // The debt is in hryvnias: a payment in a foreign currency cannot be compared with it.
        (true, RowsVat::Own) if q.contract.is_some() && !q.foreign_holder => None,
        (true, RowsVat::Own | RowsVat::InPrice | RowsVat::NonPayer) => Some((base, then)),
    })
}

/// The document whose goods a payment of `counterparty` on `side` pays for ([`paid_base`]), with the
/// rates that the payment charged.
pub fn paid_goods(
    ctx: &dyn BoundedReads,
    payment: &Document,
    side: Side,
    counterparty: &Id,
) -> Result<Option<Document>> {
    let Some(base) = paid_base(ctx, payment, side, counterparty)? else {
        return Ok(None);
    };
    let to_come = is_prior(ctx, payment, (side, counterparty), &base)?;
    Ok(Some(if to_come {
        with_rates_of(ctx, base, (side, *counterparty), payment)?
    } else {
        base
    }))
}

/// Whether `payment` pays for an invoice for payment `base` written before the registration.
fn is_prior(
    ctx: &dyn BoundedReads,
    payment: &Document,
    (side, counterparty): (Side, &Id),
    base: &Document,
) -> Result<bool> {
    let status = |date| rows_vat(ctx, &payment.org, (side, counterparty), date);
    Ok(!ctx.app().document_has(&base.doc_type, Cap::Supply(side))
        && status(payment.date)? == RowsVat::Own
        && status(base.date)? != RowsVat::Own
        && acts(ctx, payment)?)
}

/// The VAT of the money `amount` that the payment of `q`, posted without VAT, left out: it pays for
/// an invoice for payment written before the registration, and an earlier version of the program
/// took the rate of its rows. A repost keeps the rate of the document, and saving it takes the rate
/// of the items. `None` when nothing is left out.
pub(crate) fn vat_left_out(
    ctx: &dyn PostingReads,
    q: &PaymentQuery<'_>,
    amount: Amount,
) -> Result<Option<Amount>> {
    let Some(base) = paid_base(ctx, q.payment, q.side, &q.counterparty)? else {
        return Ok(None);
    };
    if !is_prior(ctx, q.payment, (q.side, &q.counterparty), &base)? {
        return Ok(None);
    }
    // The money that settles the debt of a supply is no advance: its first event is the supply.
    let paid = resolve(ctx, q)?.filter(|p| matches!(p.source(), PaidSource::Goods(_)));
    Ok(paid.map(|p| p.vat(amount)).filter(|vat| vat.is_positive()))
}

/// `invoice` with the rates of its items on the date of `payment` in the rows that singled out no
/// VAT, unless the contract itself puts no VAT in the money ([`payments_outside_first_event`]). The
/// buyer pays the price as it stands, so the VAT is a part of it (п. 188.1 ПКУ).
fn with_rates_of(
    ctx: &dyn BoundedReads,
    mut invoice: Document,
    (side, counterparty): (Side, Id),
    payment: &Document,
) -> Result<Document> {
    let contract = invoice.header.read(DealView::F.contract)?;
    if payments_outside_first_event(ctx, side, Ref::new(counterparty), contract)? {
        return Ok(invoice);
    }

    let rates = super::VatRates::on(ctx, payment.date)?;
    for row in invoice.tables.values_mut().flatten() {
        let written = row.text_of("vatRate", "Ставка ПДВ")?;
        if written != VAT_EXEMPT && written != VAT_NON_PAYER {
            continue;
        }
        let Some(item) = row.read(ItemRowView::F.item)? else {
            continue;
        };
        let Some(item) = ctx
            .catalog_item_opt(&item.id())?
            .filter(|card| card.catalog_type == Item::CODE)
        else {
            continue;
        };
        let rate = super::item_rate(&item, &rates)?;
        let vat = super::in_gross(
            &rates,
            row.read_or_default(ItemRowView::F.total)?,
            rate.code(),
        );
        set(row, "vatRate", rate.code().to_string());
        set(row, "vat", vat.to_string());
    }
    Ok(invoice)
}

fn acts(ctx: &dyn BoundedReads, payment: &Document) -> Result<bool> {
    acts_on(
        ctx,
        &payment.org,
        &INVOICE_BEFORE_REGISTRATION,
        payment.date,
    )
}

fn set(row: &mut Row, field: &str, value: String) {
    row.insert(field.to_string(), serde_json::Value::String(value));
}
