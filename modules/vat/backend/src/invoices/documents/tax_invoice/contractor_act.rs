//! The tax invoice of type 14 «на підставі» an act of a natural person — nonresident under a
//! civil-law contract (п. 180.2, 208.2 ПКУ; пп. 14.1.122 «в»: a natural person is a nonresident
//! too). A gig contract is outside ст. 208 (п. 208.7), and so are services with the place of supply
//! outside Ukraine. The module of the act tells its services through the core
//! ([`module_sdk_ledger::vat::contractor`]); the supplier of the invoice is the counterparty card
//! that the contract names (Порядок № 1307 п. 12: the name of the nonresident and its country).

use module_sdk_ledger::caps::Cap;
use module_sdk_ledger::field_states::FieldState;
use module_sdk_ledger::kernel::{Exact, NetAmount, Rounding, format_amount_ua, format_date_ua};
use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Link, Ref, TypedRow};
use module_sdk_ledger::vat::VatRate;
use module_sdk_ledger::vat::contractor::{NonresidentServices, nonresident_services};

use super::TaxInvoiceHeader;
use super::reverse_charge::charged_on;
use crate::invoices::documents::common::already_posted;
use crate::invoices::documents::rows::{self, InvoiceRow, ROWS};
use crate::invoices::queries::not_object::NO_TAX_INVOICE;
use crate::model::codes::FirstEvent;
use crate::model::reasons::ReasonType;

/// The acts of natural persons under civil-law contracts.
pub(crate) const CONTRACTOR_ACT: Cap = Cap::ContractorAct;

/// Why an act without the services of a nonresident is no basis of a tax invoice.
pub(crate) const NOT_NONRESIDENT: &str = "Податкову накладну типу 14 складають лише на послуги нерезидента (п. 208.2 ПКУ). Виконавець за цим актом — податковий резидент, або акт складено за гіг-контрактом (п. 208.7 ПКУ).";

/// Why no tax invoice of type 14 is drawn up on the act; `None` if one may be.
pub(crate) fn refusal(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    act: &Document,
) -> Result<Option<String>> {
    let Some(services) = nonresident_services(ctx, act)? else {
        return Ok(Some(NOT_NONRESIDENT.to_string()));
    };
    if services.abroad {
        return Ok(Some(format!(
            "{NO_TAX_INVOICE}: у договорі «{}» вказано місце постачання послуг за межами України (п. 186.2, 186.3, пп. «б» п. 185.1 ПКУ)",
            services.contract
        )));
    }
    if let Some(text) = charged_on(ctx, act)? {
        return Ok(Some(text));
    }
    if let Some(text) = no_supplier(ctx, &services)? {
        return Ok(Some(text));
    }
    if !services.raised().is_positive() {
        return Ok(Some(format!(
            "Акт не збільшує першу подію: послуги оплачено раніше{}. Податкову накладну типу 14 складають датою виплати (п. 187.8 ПКУ): введіть її вручну",
            paid_on(&services)
        )));
    }
    Ok(None)
}

/// The contract names no card of the supplier, or the card of a resident.
fn no_supplier(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    services: &NonresidentServices,
) -> Result<Option<String>> {
    let (contract, performer) = (&services.contract, &services.performer);
    let Some(cp) = services.counterparty else {
        return Ok(Some(format!(
            "Постачальника для податкової накладної типу 14 не вказано. Відкрийте договір «{contract}» («Зарплата» → «Договори ЦПД і гіг-контракти») і в полі «Контрагент» оберіть картку виконавця. Якщо картки немає, створіть її з цього поля: назва «{performer}», вид «Нерезидент», країна (п. 12 Порядку № 1307)"
        )));
    };
    if module_sdk_ledger::settlements::is_nonresident(ctx, &cp.id())? {
        return Ok(None);
    }
    Ok(Some(format!(
        "У картці контрагента «{}» з договору «{contract}» вид — не «Нерезидент». Оберіть у картці вид «Нерезидент» і країну: податкова накладна типу 14 називає постачальником нерезидента (п. 12 Порядку № 1307)",
        ctx.repr(&cp.to_string())?
    )))
}

/// The act a tax invoice is entered «на підставі», with the supplier that its contract names;
/// `None` for another base and for a contract without the card of the supplier.
fn supplier_of_act(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    invoice: &Document,
) -> Result<Option<(Document, NonresidentServices, Ref<Counterparty>)>> {
    let Some(base) = invoice.based_on else {
        return Ok(None);
    };
    let Some(act) = ctx.document_opt(&base)? else {
        return Ok(None);
    };
    if !ctx.app().document_has(&act.doc_type, CONTRACTOR_ACT) {
        return Ok(None);
    }
    let Some(services) = nonresident_services(ctx, &act)? else {
        return Ok(None);
    };
    Ok(services.counterparty.map(|cp| (act, services, cp)))
}

/// The error of a tax invoice on an act that names another supplier than the contract of the act.
/// The act itself has no counterparty, so the side of the base (`BaseSide`) cannot tell it: the
/// invoice would charge the liability and the credit with a nonresident who supplied nothing.
pub(super) fn other_supplier(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    invoice: &Document,
) -> Result<Option<FieldError>> {
    let h = TaxInvoiceHeader::F;
    // A blank supplier is the error of the field itself.
    let Some(named) = invoice.header.read(h.counterparty)? else {
        return Ok(None);
    };
    let Some((act, services, supplier)) = supplier_of_act(ctx, invoice)? else {
        return Ok(None);
    };
    if named == supplier || already_posted(ctx, invoice)? {
        return Ok(None);
    }
    Ok(Some(h.counterparty.error(format!(
        "Податкову накладну складено на підставі «{}», а в договорі «{}» контрагент — «{}»: послуги надав він, а не «{}». Накладну на послуги іншого нерезидента введіть на підставі його акта",
        ctx.repr(&act.id.to_string())?,
        services.contract,
        ctx.repr(&supplier.to_string())?,
        ctx.repr(&named.to_string())?,
    ))))
}

/// The supplier of a tax invoice on an act is read-only: it comes from the contract of the act.
pub(super) fn supplier_state(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    invoice: &Document,
) -> Result<Option<(String, FieldState)>> {
    Ok(supplier_of_act(ctx, invoice)?.map(|(_, services, _)| {
        let hint = format!(
            "Береться з договору «{}» акта-підстави: поки підстава є, не змінюється",
            services.contract
        );
        (
            TaxInvoiceHeader::F.counterparty.name().to_string(),
            FieldState::read_only().with_hint(hint),
        )
    }))
}

/// « (до 10.12.2026, 10 000,00)» of what was paid before the act.
fn paid_on(services: &NonresidentServices) -> String {
    match services.prepaid_on {
        Some(day) => format!(
            " (по {}, {})",
            format_date_ua(day),
            format_amount_ua(services.prepaid)
        ),
        None => String::new(),
    }
}

/// The tax invoice of type 14 on the act: the part of its value that no earlier payment covered,
/// at the basic rate on top (п. 190.2, 208.2 ПКУ), dated by the act.
pub(super) fn draft(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    act: &Document,
    doc: &mut Document,
) -> Result<()> {
    if let Some(reason) = refusal(ctx, act)? {
        return Err(Error::business(reason));
    }
    let Some(services) = nonresident_services(ctx, act)? else {
        return Err(Error::business(NOT_NONRESIDENT));
    };
    let h = TaxInvoiceHeader::F;
    if let Some(cp) = services.counterparty {
        rows::set(&mut doc.header, h.counterparty, cp);
    }
    rows::set_taken(
        &mut doc.header,
        h.reason_type,
        ReasonType::NonresidentServices,
    );
    rows::set(&mut doc.header, h.first_event, FirstEvent::Shipment);
    rows::set(&mut doc.header, h.source_document, Link::new(act.id));
    doc.date = act.date;
    *doc.rows_mut(ROWS) = invoice_rows(&services);
    let title = ctx.repr(&act.id.to_string())?;
    doc.comment = format!("ПДВ на послуги нерезидента (п. 208.2 ПКУ): {title}");
    if services.prepaid.is_positive() {
        doc.comment.push_str(&format!(
            ". Без оплаченого раніше{}: на нього накладна датою виплати (п. 187.8 ПКУ)",
            paid_on(&services)
        ));
    }
    Ok(())
}

/// The rows of the invoice: the works of the act; when a part of them was paid before, every row
/// has its share of the rest, and the last takes the remainder.
fn invoice_rows(services: &NonresidentServices) -> Vec<Row> {
    let (total, raised) = (services.total(), services.raised());
    let f = InvoiceRow::F;
    let mut left = raised;
    let mut out = Vec::new();
    let mut lines = services.lines.iter().peekable();
    while let Some((name, amount)) = lines.next() {
        let net = if lines.peek().is_none() {
            left
        } else {
            match (Exact::from(*amount) * Exact::from(raised)).checked_div(Exact::from(total)) {
                Some(share) => share.round(Rounding::Kopeck),
                // An act without a value has no share to give.
                None => Amount::ZERO,
            }
        };
        left -= net;
        if !net.is_positive() {
            continue;
        }
        let mut row = Row::new();
        rows::set_taken(&mut row, f.description, name.clone());
        rows::set(&mut row, f.amount, NetAmount::from_amount(net));
        rows::set_taken(&mut row, f.vat_rate, VatRate::Twenty);
        out.push(row);
    }
    out
}
