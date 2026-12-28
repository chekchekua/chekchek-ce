//! «Протокол інвентаризаційної комісії», the print form of `closing.count_protocol`: the counts with
//! their shortages and surpluses, the causes, the proposals and the approval of the head
//! (Положення № 879, розд. IV п. 1–2).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Align, Col, Table};
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::sheet::Sheet;
use module_sdk_ledger::typed::{FieldSet, TypedRow};

use crate::documents::count_common::opened;
use crate::documents::count_protocol::{
    COUNT_PROTOCOL, ProtocolHeader, ProtocolTables, ProtocolTotals, completed_on,
};

/// Code of the form.
pub const COUNT_PROTOCOL_FORM: &str = "closing.count_protocol_form";
const TITLE: &str = "Протокол інвентаризаційної комісії";

/// «Протокол інвентаризаційної комісії».
pub struct CountProtocolForm;

/// The counts and the totals.
fn results(doc: &Document) -> Result<Table> {
    let mut table = Table::new(vec![
        Col::fixed("№ з/п", 9, Align::Center),
        Col::text("Акт (опис) інвентаризації", 3),
        Col::number("Нестача, грн"),
        Col::number("Лишок, грн"),
        Col::text("Інші результати", 2),
        Col::text("Причини", 2),
        Col::text("Пропозиція комісії", 3),
    ])
    .size(85);
    let amount = |a: Option<Amount>| format::blank_or(a.filter(|a| !a.is_zero()), format::amount);
    let rows = doc.table_draft(ProtocolTables::F.count_results).strict()?;
    for (i, row) in rows.into_iter().enumerate() {
        let text = |t: Option<String>| format::blank_or(t, |t| t);
        table.row(vec![
            (i + 1).to_string(),
            text(row.count_act),
            amount(row.shortage_amount),
            amount(row.surplus_amount),
            text(row.findings),
            text(row.difference_cause),
            text(row.proposal),
        ]);
    }
    let t = ProtocolTotals::F;
    table.bold_row(vec![
        String::new(),
        "Разом".to_string(),
        amount(doc.totals.read(t.shortage_amount)?),
        amount(doc.totals.read(t.surplus_amount)?),
        String::new(),
        String::new(),
        String::new(),
    ]);
    Ok(table)
}

impl PrintForm for CountProtocolForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(COUNT_PROTOCOL_FORM, TITLE)
            .document(COUNT_PROTOCOL)
            .default_form()
            .landscape()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "протокол друкується з документа «Протокол інвентаризаційної комісії»",
            ));
        };
        let h = ProtocolHeader::read_draft(&doc.header).strict()?;

        let mut sheet = Sheet::of(ctx, doc, TITLE)?;
        sheet.landscape().approved();
        opened(
            ctx,
            doc,
            &mut sheet,
            &h.order,
            &doc.table(ProtocolTables::F.commission)?,
            &format!(
                "розглянула результати інвентаризації, завершеної {}.",
                format::date(completed_on(doc, h.count_completed_on))
            ),
        )?;
        sheet
            .info(
                "Дата затвердження керівником",
                format::blank_or(h.approved_on, format::date),
            )
            .lines(results(doc)?);
        if let Some(conclusion) = h.commission_conclusion {
            sheet.note(format!("Висновок комісії: {conclusion}"));
        }
        sheet.accountant("Головний бухгалтер");
        sheet.source(doc)
    }
}
