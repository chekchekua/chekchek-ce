//! The payments to nonresidents for services supplied in Ukraine that raise the first event and
//! have no tax invoice of the recipient (type 14). The liabilities of the recipient arise on the
//! date of the payment or of the document of the supply, whichever is earlier (п. 187.8, 208.2
//! ПКУ), so such a payment is a liability not charged. One list for the rule
//! `vat.reverse_charge_nonresident`, the signal of «Потребує уваги» and the run of «Сформувати ПН».

use module_sdk_ledger::document::party::deal_party_id;
use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, TypedRow};
use module_sdk_ledger::vat::VatRates;

use crate::invoices::documents::based_on::{Supplied, supplied_by};
use crate::invoices::documents::rows::InvoiceRow;
use crate::invoices::documents::tax_invoice::{
    TaxInvoiceHeader, reverse_charge_refusal, reverse_charge_rows,
};
use crate::invoices::documents::{TAX_INVOICE, generator, is_reverse_charge};
use crate::invoices::queries::first_event::ContractKey;
use crate::model::sources::{REVERSE_CHARGE, is_payment};

/// A payment to a nonresident that raised the first event and has no tax invoice of type 14.
#[derive(Debug, Clone)]
pub struct UnchargedPayment {
    pub payment: Document,
    /// The base in hryvnias, without VAT: the part that raises the first event.
    pub base: Amount,
    /// The liability that the tax invoice would charge.
    pub vat: Amount,
    /// Whether the books show that the contract is of services. Otherwise nothing has been received
    /// under it yet, and only the accountant knows what the payment is for.
    pub services: bool,
}

/// The uncharged payments of the organization from `from` to `to`, by date.
pub fn uncharged(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Option<Date>,
    to: Option<Date>,
) -> Result<Vec<UnchargedPayment>> {
    let types: Vec<String> = ctx
        .app()
        .documents_with(REVERSE_CHARGE)
        .into_iter()
        .filter(|t| is_payment(ctx.app(), t))
        .collect();
    if types.is_empty() {
        return Ok(Vec::new());
    }
    let payments = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(types),
        from,
        to,
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;
    let mut out = Vec::new();
    for payment in payments {
        out.extend(of_payment(ctx, payment)?);
    }
    Ok(out)
}

/// What `payment` leaves uncharged; `None` if it is not to a nonresident for services supplied in
/// Ukraine, does not raise the first event, or is already in a tax invoice.
fn of_payment(ctx: &ReadCtx<'_>, payment: Document) -> Result<Option<UnchargedPayment>> {
    let Some(supplier) = deal_party_id(ctx.app(), &payment)? else {
        return Ok(None);
    };
    if !module_sdk_ledger::settlements::is_nonresident(ctx, &supplier)?
        || !ctx.is_vat_payer(&payment.org, payment.date)?
    {
        return Ok(None);
    }

    let contract = payment.header.read(TaxInvoiceHeader::F.contract)?;
    let supplied = match &contract {
        Some(c) => supplied_by(ctx, &payment.org, &Ref::<Counterparty>::new(supplier), c)?,
        None => Supplied::Nothing,
    };
    // The VAT of imported goods is paid at customs (п. 187.8 ПКУ).
    if supplied == Supplied::Goods || reverse_charge_refusal(ctx, &payment)?.is_some() {
        return Ok(None);
    }
    let key = ContractKey {
        counterparty: Some(supplier),
        contract: contract.map(|c| c.id()),
    };
    if invoiced_apart(ctx, &payment, key)? {
        return Ok(None);
    }

    let rates = VatRates::on(ctx, payment.date)?;
    let (mut base, mut vat) = (Amount::ZERO, Amount::ZERO);
    for row in reverse_charge_rows(ctx, &payment)? {
        let f = InvoiceRow::F;
        if let (Some(net), Some(rate)) = (row.read(f.amount)?, row.read(f.vat_rate)?) {
            base += net.amount();
            vat += rates.on_net(rate, net).vat();
        }
    }
    Ok(base.is_positive().then_some(UnchargedPayment {
        payment,
        base,
        vat,
        services: supplied == Supplied::Services,
    }))
}

/// Whether a tax invoice of type 14 of the contract, drawn up in the month of the payment, takes it
/// in without naming it: entered by hand without a source, or «на підставі» a later act.
fn invoiced_apart(ctx: &ReadCtx<'_>, payment: &Document, key: ContractKey) -> Result<bool> {
    let h = TaxInvoiceHeader::F;
    for invoice in generator::posted_of_contract(ctx, &payment.org, key, TAX_INVOICE)? {
        if !is_reverse_charge(&invoice)? || Period::of(invoice.date) != Period::of(payment.date) {
            continue;
        }
        let Some(source) = invoice.header.read(h.source_document)? else {
            return Ok(true);
        };
        if ctx
            .document_opt(&source.id())?
            .is_some_and(|d| d.moment() > payment.moment())
        {
            return Ok(true);
        }
    }
    Ok(false)
}
