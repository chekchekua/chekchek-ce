//! `hr.time_allocation_print` — «Облік часу за об'єктами витрат», document `hr.time_allocation`: the
//! details of a primary document (Закон № 996-XIV ст. 9 ч. 2: the name, the date, the enterprise,
//! the content and the volume in hours, the positions and the signatures). There is no standard
//! form.

use module_sdk_ledger::kernel::Hours;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::{
    data,
    data::{Align, Col, Table},
};
use module_sdk_ledger::typed::TypedRow;
use serde::Serialize;

use crate::domain::text::OrBlank;
use crate::hr::documents::time_allocation::{
    TIME_ALLOCATION, TimeAllocationHeader, TimeAllocationTables,
};
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::print::common::{data_value, executor, item_name, position_on, unverified};
use crate::print::common::{expect_document, head_signature, org_block, source};

pub const TIME_ALLOCATION_PRINT: &str = "hr.time_allocation_print";

const TEMPLATE: &str = include_str!("../../../../../templates/time_allocation.typ");

/// «Облік часу за об'єктами витрат».
pub struct TimeAllocationPrint;

/// The data of the template.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct TimeAllocationData {
    frame: Value,
    org: Value,
    number: String,
    date: String,
    subtitle: String,
    period: String,
    division: String,
    rows: Value,
    head: Value,
    signatures: [Value; 1],
}

fn hours_text(h: Hours) -> String {
    format::decimal(h.value().normalize(), 0, 2)
}

impl PrintForm for TimeAllocationPrint {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(TIME_ALLOCATION_PRINT, "Облік часу за об'єктами витрат")
            .document(TIME_ALLOCATION)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let title = "Облік часу за об'єктами витрат";
        let doc = expect_document(input, title)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = TimeAllocationHeader::F;
        let mut t = Table::new(vec![
            Col::fixed("№ з/п", 8, Align::Center),
            Col::text("Прізвище, ім'я, по батькові", 3),
            Col::fixed("Табель\u{ad}ний номер", 15, Align::Center),
            Col::text("Посада (професія)", 2),
            Col::text("Об'єкт витрат або напрям", 3),
            Col::fixed("День", 18, Align::Center),
            Col::fixed("Годин", 14, Align::Right),
            Col::text("Зміст роботи", 3),
        ])
        .size(80)
        .numbers();

        let mut all = Hours::ZERO;
        for (i, r) in doc
            .table(TimeAllocationTables::F.rows)?
            .into_iter()
            .enumerate()
        {
            let emp = Employee::load(ctx, &r.employee.id())?;
            let target = match (r.cost_object, r.direction) {
                (Some(object), _) => item_name(ctx, Some(object.id()))?,
                (None, Some(direction)) => direction.label().to_string(),
                (None, None) => "Без об'єкта витрат".to_string(),
            };
            all += r.hours;
            t.row(vec![
                (i + 1).to_string(),
                emp.name.clone(),
                emp.code.clone(),
                position_on(ctx, &doc.org, &emp, doc.date)?,
                target,
                r.work_date.map(format::date).or_blank(),
                hours_text(r.hours),
                r.work_content.or_blank(),
            ]);
        }
        let mut last = vec![String::new(); 8];
        last[1] = "Разом".to_string();
        last[6] = hours_text(all);
        t.bold_row(last);
        t.fit_width(data::PORTRAIT_WIDTH_MM);

        let data = data_value(&TimeAllocationData {
            frame: data::document_frame(ctx, doc, title),
            org: org_block(&org),
            number: doc.number.clone(),
            date: format::date(doc.date),
            subtitle: unverified("Довільна форма (ст. 9 Закону № 996-XIV)"),
            period: doc.header.read_req(h.period)?.label_ua(),
            division: item_name(ctx, doc.header.read(h.division)?.map(|d| d.id()))?,
            rows: t.to_json(),
            head: head_signature(&org),
            signatures: [executor(ctx, "Відповідальний за облік часу")],
        });
        Ok(source(TEMPLATE, data, data::document_file_name(title, doc)))
    }
}
