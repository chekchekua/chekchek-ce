//! «Заява про зарахування зустрічних однорідних вимог», the print form of «Взаємозалік
//! заборгованостей» (`trade.debt_offset`) made by a notice of one party (ЦКУ ст. 601 ч. 2): the
//! organization sets off its claim on the counterparty against the counterparty's claim on it, both
//! due (ч. 1).
//!
//! Mandatory details (Art. 9 of Law 996-XIV): the title, number and date; the sender (the
//! organization) and the addressee with their codes; the content of the operation (both claims with
//! their contracts and amounts, the amount offset, the reference to ст. 601 ЦК); the amount in
//! words; the position and name of the head of the organization with a place to sign.

use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data;
use module_sdk_ledger::print::data::{Col, Frame, Table};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::FieldSet;
use serde::Serialize;

use super::offset_act::{act_currency, unit};
use crate::documents::codes::DEBT_OFFSET;
use crate::documents::debt_offset::DebtOffsetHeader;
use crate::print::common::{contract_text, under_contract};

/// Code of the form.
pub const OFFSET_NOTICE: &str = "trade.offset_notice";

const TEMPLATE: &str = include_str!("../../../../templates/offset_notice.typ");

/// «Заява про зарахування зустрічних однорідних вимог».
pub struct OffsetNotice;

/// The data of the form (`templates/offset_notice.typ`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NoticeData<'a> {
    frame: Frame,
    title: &'static str,
    number: &'a str,
    date: String,
    org: &'a Party,
    counterparty: &'a Party,
    preamble: String,
    lines: Table,
    points: Vec<String>,
    totals: Vec<[String; 2]>,
    words: String,
    sending: Option<String>,
    signatures: Vec<Value>,
    comment: &'a str,
}

impl PrintForm for OffsetNotice {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(
            OFFSET_NOTICE,
            "Заява про зарахування зустрічних однорідних вимог",
        )
        .document(DEBT_OFFSET)
        .primary_document()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "«Заява про зарахування зустрічних однорідних вимог» друкується з документа",
            ));
        };
        let f = DebtOffsetHeader::F;
        let h = DebtOffsetHeader::read_draft(&doc.header).strict()?;
        let title = "Заява про зарахування зустрічних однорідних вимог";
        let org = ctx.organization(&doc.org, doc.date)?;
        let Some(cp_ref) = h.counterparty else {
            return Err(Error::field(f.counterparty.name(), "Оберіть контрагента"));
        };
        let cp = ctx.party(&cp_ref.id(), doc.date)?;
        let Some(amount) = h.amount else {
            return Err(Error::field(f.amount.name(), "Вкажіть суму заліку"));
        };
        // The amount of an offset is in the currency of its contracts, as in the act.
        let currency = act_currency(ctx, h.customer_contract)?;
        let unit = unit(&currency);
        let in_currency = CurAmount::new(amount, currency);
        let customer_contract = contract_text(ctx, doc, f.customer_contract.name())?;
        let supplier_contract = contract_text(ctx, doc, f.supplier_contract.name())?;
        let mut table = Table::new(vec![
            Col::center("№"),
            Col::text("Вимога", 3),
            Col::text("Підстава (договір)", 2),
            Col::number(&format!("Зараховується, {unit}")),
        ]);
        table.row(vec![
            "1".into(),
            format!("{} до {}", org.name, cp.name),
            customer_contract.clone(),
            format::amount(amount),
        ]);
        table.row(vec![
            "2".into(),
            format!("{} до {}", cp.name, org.name),
            supplier_contract.clone(),
            format::amount(amount),
        ]);
        table.fit_width(data::PORTRAIT_WIDTH_MM);
        let preamble = format!(
            "{} повідомляє {} про зарахування зустрічних однорідних вимог, строк виконання яких настав, на підставі частини другої статті 601 Цивільного кодексу України:",
            org.full_name, cp.full_name
        );
        let points = vec![
            format!(
                "Вимога {} до {} {} — у сумі {} {unit}.",
                org.name,
                cp.name,
                under_contract(&customer_contract),
                format::amount(amount)
            ),
            format!(
                "Вимога {} до {} {} — у сумі {} {unit}.",
                cp.name,
                org.name,
                under_contract(&supplier_contract),
                format::amount(amount)
            ),
            format!(
                "Зустрічні вимоги вважаються припиненими зарахуванням на суму {} {unit} ({}) з дня отримання цієї заяви.",
                format::amount(amount),
                words::words_lower(in_currency)
            ),
        ];
        let data = NoticeData {
            frame: Frame::document(ctx, doc, title),
            title,
            number: &doc.number,
            date: format::date_long(doc.date),
            org: &org,
            counterparty: &cp,
            preamble,
            lines: table,
            points,
            totals: vec![["Сума зарахування".to_string(), format::amount(amount)]],
            words: words::words(in_currency),
            sending: h.sending_method,
            signatures: vec![data::head_signature("Керівник", &org)],
            comment: &doc.comment,
        };
        data::source(TEMPLATE, &data, data::document_file_name(title, doc))
    }
}
