//! «Заявка на оплату рахунку постачальника», the default print form of «Рахунок постачальника»
//! (`trade.supplier_invoice`). The invoice itself is the supplier's paper, so the program prints the
//! internal request: whose invoice, for what amount, by what day and to what account it is to be
//! paid, signed by the head of the organization (`crate::print::party_change`).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Col, Table};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::TypedRow;

use crate::documents::codes::SUPPLIER_INVOICE;
use crate::documents::common::{GOODS, SERVICES, doc_vat_mode};
use crate::documents::supplier_invoice::SupplierInvoiceHeader;
use crate::print::common::{
    Sums, contract_currency, contract_text, currency_suffix, due_date, printed_text, prints_vat,
    read_tables,
};
use crate::print::party_change::{Act, ActParty, build_in};

/// Code of the form.
pub const PAYMENT_REQUEST: &str = "trade.supplier_invoice_payment_request";

/// «Заявка на оплату рахунку постачальника».
pub struct PaymentRequest;

impl PrintForm for PaymentRequest {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(PAYMENT_REQUEST, "Заявка на оплату рахунку постачальника")
            .document(SUPPLIER_INVOICE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "«Заявка на оплату рахунку постачальника» друкується з документа",
            ));
        };
        let f = SupplierInvoiceHeader::F;
        let currency = contract_currency(ctx, doc, f.contract.name())?;
        let mode = doc_vat_mode(ctx, doc)?;
        let lines = read_tables(ctx, doc, &[GOODS, SERVICES], mode)?;
        let sums = Sums::of(&lines, currency);
        let suffix = currency_suffix(currency);
        let mut table = columns(&suffix);
        table.row(vec![
            "1".into(),
            number_and_date(doc)?,
            contract_text(ctx, doc, f.contract.name())?,
            due_date(ctx, doc)?,
            format::amount(sums.total),
        ]);
        build_in(
            ctx,
            doc,
            Act {
                title: "Заявка на оплату рахунку постачальника",
                subtitle: "",
                parties: vec![ActParty::Org("Платник")],
                basis: String::new(),
                preamble: String::new(),
                points: points(ctx, doc, prints_vat(mode, &lines), &sums)?,
                table,
                total: (format!("До сплати{suffix}"), sums.total),
                words_label: "До сплати",
            },
            words::words(sums.total_cur()),
        )
    }
}

/// The points of the request: the payee with its account, and the VAT within the sum.
fn points(ctx: &PrintCtx<'_>, doc: &Document, with_vat: bool, sums: &Sums) -> Result<Vec<String>> {
    let mut points = Vec::new();
    if let Some(cp) = doc.header.read(SupplierInvoiceHeader::F.counterparty)? {
        let supplier = ctx.party(&cp.id(), doc.date)?;
        let mut payee = format!("Одержувач: {}", supplier.full_name);
        if !supplier.code.is_empty() {
            payee.push_str(&format!(", {} {}", supplier.code_caption(), supplier.code));
        }
        if !supplier.iban.is_empty() {
            payee.push_str(&format!(", рахунок {}", supplier.iban));
        }
        payee.push('.');
        points.push(payee);
    }
    points.push(if with_vat {
        format!("У сумі рахунку ПДВ {}.", format::amount(sums.vat))
    } else {
        "Рахунок без ПДВ.".to_string()
    });
    Ok(points)
}

/// The columns of the invoice to pay; `suffix` names the currency.
fn columns(suffix: &str) -> Table {
    Table::new(vec![
        Col::center("№"),
        Col::text("Рахунок постачальника", 3),
        Col::text("Договір", 2),
        Col::center("Оплатити до"),
        Col::number(&format!("Сума{suffix}")),
    ])
}

/// «№ … від …» of the supplier's invoice; without its date, the date of the document.
fn number_and_date(doc: &Document) -> Result<String> {
    let f = SupplierInvoiceHeader::F;
    let issued = match doc.header.read(f.supplier_date)? {
        Some(day) => day,
        None => doc.date,
    };
    let number = printed_text(doc, f.supplier_number)?;
    Ok(format!("№ {number} від {}", format::date(issued)))
}
