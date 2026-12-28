//! `payroll.piece_work_form`: «Наряд на відрядну роботу» for the document
//! `payroll.piece_work_order`.
//!
//! There is no standard form in force, so it carries the mandatory details of a primary document
//! (ч. 2 ст. 9 Закону № 996-XIV): the works in physical and money units, the workers with their
//! parts and the signatures of those who gave, did and accepted the work.

use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Align, Col, Table},
    format, words,
};
use module_sdk_ledger::typed::TypedRow;
use serde::Serialize;

use crate::domain::text::OrBlank;
use crate::hr::{Employee, position_on};
use crate::payroll::documents::piece_work::PIECE_WORK_ORDER;
use crate::payroll::documents::piece_work::model::{PieceWorkHeader, WORKERS, WORKS};
use crate::payroll::print::common::OrderData;
use crate::print::common::expect_document;

const TITLE: &str = "Наряд на відрядну роботу";

/// A table of the form under its title.
#[derive(Serialize)]
struct TitledTable {
    title: &'static str,
    table: Value,
}

impl TitledTable {
    fn json(title: &'static str, table: Value) -> Result<Value> {
        Ok(serde_json::to_value(TitledTable { title, table })?)
    }
}

/// Form `payroll.piece_work_form`.
pub struct PieceWorkForm;

impl PrintForm for PieceWorkForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new("payroll.piece_work_form", TITLE)
            .document(PIECE_WORK_ORDER)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, TITLE)?;
        let mut d = OrderData::new(TITLE, false);
        d.line(
            "Підстава",
            doc.header.read(PieceWorkHeader::F.basis)?.or_blank(),
            Some("документ, яким встановлено розцінки (ст. 97 КЗпП)"),
        );
        let (works, total) = works_table(ctx, doc)?;
        d.sections
            .push(TitledTable::json("Виконані й прийняті роботи", works)?);
        d.sections
            .push(TitledTable::json("Виконавці", workers_table(ctx, doc)?)?);
        d.words = words::words_uah(total);
        d.words_label = "Заробіток за нарядом";
        d.head = false;
        d.signatures = json!([
            data::signature("Наряд видав", "", &SignatoryName::BLANK),
            data::signature("Роботу виконав", "", &SignatoryName::BLANK),
            data::signature("Роботу прийняв", "", &SignatoryName::BLANK),
        ]);
        d.build(ctx, doc)
    }
}

/// The works with the rates and the earnings of the order.
fn works_table(ctx: &PrintCtx<'_>, doc: &Document) -> Result<(Value, Amount)> {
    let mut t = Table::new(vec![
        Col::fixed("№ з/п", 10, Align::Center),
        Col::text("Робота (операція)", 2),
        Col::text("Виріб", 2),
        Col::fixed("Прийнято, кількість", 24, Align::Right),
        Col::fixed("Розцінка, грн", 24, Align::Right),
        Col::fixed("Сума, грн", 26, Align::Right),
    ]);
    let mut total = Amount::ZERO;
    for (i, w) in doc.table_draft(WORKS).strict()?.iter().enumerate() {
        let item = match w.product {
            Some(item) => ctx.catalog_item(&item.id())?.name,
            None => String::new(),
        };
        total += w.amount.into_iter().sum::<Amount>();
        t.row(vec![
            (i + 1).to_string(),
            w.work.clone().or_blank(),
            item,
            w.qty.map(|q| format::decimal(q.decimal(), 0, 3)).or_blank(),
            w.piece_rate
                .map(|p| format::decimal(p.decimal(), 2, 4))
                .or_blank(),
            w.amount.map(format::amount).or_blank(),
        ]);
    }
    t.bold_row(vec![
        String::new(),
        "Разом".to_string(),
        String::new(),
        String::new(),
        String::new(),
        format::amount(total),
    ]);
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok((t.to_json(), total))
}

/// The workers with the coefficients, the hours and the parts of the earnings.
fn workers_table(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Value> {
    let mut t = Table::new(vec![
        Col::fixed("№ з/п", 10, Align::Center),
        Col::text("Прізвище, ім'я, по батькові", 3),
        Col::text("Посада (професія)", 2),
        Col::fixed("КТУ", 14, Align::Right),
        Col::fixed("Години", 16, Align::Right),
        Col::fixed("Сума, грн", 26, Align::Right),
    ]);
    for (i, w) in doc.table_draft(WORKERS).strict()?.iter().enumerate() {
        let (name, position) = match w.employee {
            Some(e) => {
                let emp = Employee::load(ctx, &e.id())?;
                let position = position_on(ctx, &doc.org, &emp, doc.date)?;
                (emp.name, position)
            }
            None => (String::new(), String::new()),
        };
        t.row(vec![
            (i + 1).to_string(),
            name,
            position,
            w.participation
                .map(|k| format::decimal(k.exact().decimal(), 0, 4))
                .or_blank(),
            w.hours.map(|h| format::decimal(h.value(), 0, 2)).or_blank(),
            w.amount.map(format::amount).or_blank(),
        ]);
    }
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok(t.to_json())
}
