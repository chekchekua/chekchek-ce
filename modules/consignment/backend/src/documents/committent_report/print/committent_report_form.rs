//! «Звіт комісіонера комітентові» (`consignment.committent_report_form`), the print form of «Звіт
//! комітентові»: the committent and the commission agent, the contract, the goods sold and the
//! proceeds, the fee with its VAT and what is due to the committent (ЦКУ ст. 1022 ч. 1; ст. 9 Закону
//! № 996-XIV).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::{FieldId, Kind, TypedRow};

use crate::documents::codes::CommittentReport;
use crate::documents::committent_report::{
    CommittentReportHeader, CommittentReportLine, CommittentReportTables, CommittentReportTotals,
};
use crate::documents::lines::{Priced, goods_table};
use crate::print::common::{
    Form, contract_text, counterparty, document, our_signature, their_signature,
};

/// Code of the form.
pub const COMMITTENT_REPORT_FORM: &str = "consignment.committent_report_form";

const TITLE: &str = "Звіт комісіонера комітентові";
const TEMPLATE: &str = include_str!("../../../../templates/committent_report_form.typ");

/// «Звіт комісіонера комітентові».
pub struct CommittentReportForm;

impl PrintForm for CommittentReportForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(COMMITTENT_REPORT_FORM, TITLE)
            .document(CommittentReport::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let f = CommittentReportHeader::F;
        let to_pay = total(doc, CommittentReportTotals::F.to_pay)?;
        let period = match (
            doc.header.read(f.period_from)?,
            doc.header.read(f.period_to)?,
        ) {
            (Some(from), Some(to)) => {
                format!("з {} по {}", format::date(from), format::date(to))
            }
            _ => String::new(),
        };

        let form = Form {
            title: TITLE.into(),
            parties: vec![
                (
                    "Комітент".into(),
                    counterparty(ctx, doc, doc.header.read(f.counterparty)?)?,
                ),
                ("Комісіонер".into(), Some(org.clone())),
            ],
            info: vec![
                (
                    "Договір комісії".into(),
                    contract_text(ctx, doc.header.read(f.contract)?)?,
                ),
                ("Звітний період".into(), period),
            ],
            sections: vec![(
                "Продані товари".into(),
                goods_table(
                    ctx,
                    doc,
                    CommittentReportTables::F.goods,
                    Priced::average(CommittentReportLine::F.amount.any()),
                )?,
            )],
            totals: totals(doc)?,
            words: words::words_uah(to_pay),
            words_label: "До перерахування комітенту".into(),
            signatures: vec![
                our_signature("Звіт склав (комісіонер)", &org),
                their_signature("Звіт прийняв (комітент)"),
            ],
            ..Default::default()
        };
        form.source(ctx, doc, TEMPLATE)
    }
}

/// A total of the document (zero for a blank draft, as the form shows it).
fn total(doc: &Document, field: FieldId<Amount, impl Sized>) -> Result<Amount> {
    doc.totals.read_or_default(field)
}

/// The proceeds, what goes off them and what is due to the committent.
fn totals(doc: &Document) -> Result<Vec<(String, String)>> {
    let t = CommittentReportTotals::F;
    let percent = doc
        .header
        .read_or_default(CommittentReportHeader::F.fee_percent)?;
    let mut out = vec![("Виручка".to_string(), format::amount(total(doc, t.total)?))];

    let withheld = total(doc, t.withheld_vat)?;
    if !withheld.is_zero() {
        out.push((
            "ПДВ з ціни продажу, який сплачує комісіонер".to_string(),
            format::amount(withheld),
        ));
    }

    let (fee, vat) = (total(doc, t.fee)?, total(doc, t.fee_vat)?);
    let fee_text = if vat.is_zero() {
        format::amount(fee)
    } else {
        format!(
            "{}, у т. ч. ПДВ {}",
            format::amount(fee),
            format::amount(vat)
        )
    };
    out.push((
        // A fee entered by hand is not the percent of the contract.
        if doc
            .header
            .read_or_default(CommittentReportHeader::F.fee_manual)?
        {
            "Винагорода комісіонера".to_string()
        } else {
            format!(
                "Винагорода комісіонера ({} %)",
                format::decimal(percent.value(), 0, 2)
            )
        },
        fee_text,
    ));
    // A blank flag means no: the fee is taken from the proceeds.
    if fee.is_positive()
        && doc
            .header
            .read_or_default(CommittentReportHeader::F.fee_paid_separately)?
    {
        out.push((
            "Винагороду комітент сплачує окремим платежем".to_string(),
            format::amount(fee),
        ));
    }
    out.push((
        "До перерахування комітенту".to_string(),
        format::amount(total(doc, t.to_pay)?),
    ));
    Ok(out)
}
