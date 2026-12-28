//! «Відомість МШП в експлуатації», the default form of the report
//! `inventory.low_value_statement`: the statement with blank columns «Фактично» and «Відхилення»,
//! which the commission fills in when it compares the presence of the items with the operational
//! record (Положення № 879 розд. III п. 4.1 абз. 2).

use module_sdk_ledger::people;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Col, Frame, PersonLine, Table};
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::signers::ActSigners;
use module_sdk_ledger::typed::ReportParams;

use crate::print::act::ActData;
use crate::print::common::item_text;
use crate::print::low_value::place_text;
use crate::reports::low_value_statement::{
    LOW_VALUE_STATEMENT, LowValueStatementParams, TITLE, records,
};

/// Code of the form.
pub const LOW_VALUE_STATEMENT_FORM: &str = "inventory.low_value_statement_form";

/// «Відомість МШП в експлуатації».
pub struct LowValueStatementForm;

impl PrintForm for LowValueStatementForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(LOW_VALUE_STATEMENT_FORM, TITLE)
            .report(LOW_VALUE_STATEMENT)
            .default_form()
            .landscape()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Report { params, result, .. } = input else {
            return Err(Error::internal(format!("«{TITLE}» друкується зі звіту")));
        };
        let p = LowValueStatementParams::from_params(params)?;
        let org = ctx.organization(&p.org.id(), p.date)?;
        let rows = records(ctx, &p)?;

        let mut lines = Table::new(vec![
            Col::center("№"),
            Col::text("Відповідальна особа", 2),
            Col::text("Місце експлуатації", 1),
            Col::text("Предмет", 2),
            Col::center("Номенкл. номер"),
            Col::center("Од. вим."),
            Col::number("За обліком"),
            Col::number("Фактично"),
            Col::number("Відхилення"),
            Col::text("Підпис особи", 1),
        ]);
        for (i, r) in rows.iter().enumerate() {
            let item = item_text(ctx, r.item)?;
            let person = people::signatory_of(ctx, r.responsible, p.date)?;
            lines.row(vec![
                (i + 1).to_string(),
                PersonLine::of(person.as_ref()).to_string(),
                place_text(ctx, r.division)?,
                item.name,
                item.code,
                item.unit,
                format::qty(r.qty),
                String::new(),
                String::new(),
                String::new(),
            ]);
        }
        ActData {
            frame: Frame::report(TITLE, &result.subtitle, true),
            title: TITLE,
            number: "",
            date: format::date_long(p.date),
            org: &org,
            approval: None,
            info: Vec::new(),
            opening:
                "Фактичну наявність звіряють з цією відомістю; виявлену нестачу оформлюють актом."
                    .to_string(),
            lines,
            count: rows.len(),
            totals: Vec::new(),
            words: String::new(),
            accounts: None,
            comment: "",
            signatures: ActSigners::of(&org, Vec::new(), None).drew_up_as("Склав"),
        }
        .source(format!("{TITLE} {}", result.subtitle))
    }
}
