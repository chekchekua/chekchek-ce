//! `payroll.diia_limit_opening_note`: «Довідка: дохід спеціалістів Дія Сіті до початку обліку» for
//! the document `payroll.diia_limit_opening`.
//!
//! There is no standard form, so it is a statement of the accounting department with the mandatory
//! details of a document (ст. 9 Закону № 996-XIV): the specialists and their income taxed at 5 %
//! from 1 January to the start of accounting, for the annual limit (ПКУ пп. 170.14¹.3).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;

use module_sdk_ledger::print::{
    data,
    data::{Col, Table},
    format,
};
use serde::Serialize;

use crate::hr::Employee;
use crate::payroll::documents::diia_limit_opening::{DiiaLimitOpening, ROWS};
use crate::payroll::print::common::OrderData;
use crate::print::common::{expect_document, json_of};

/// The basis under the total.
const NOTE: &str = "ПКУ пп. 170.14¹.3: ставка 5 % застосовується до доходу спеціаліста, що не перевищує еквівалент 240 тисяч євро за календарний рік за курсом НБУ на 1 січня; дохід, оподаткований за ставкою 18 % у порядку пп. 170.14¹.4–170.14¹.6, до цього розміру не включається. Суми — дохід, нарахований організацією з 1 січня до початку обліку в програмі (додаток 4ДФ, ознаки 101 і 102 з податком 5 %).";

const TITLE: &str = "Довідка: дохід спеціалістів Дія Сіті до початку обліку";

/// The section of the form: the specialists and the basis under them.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct LimitNote {
    table: Value,
    note: &'static str,
}

/// Form `payroll.diia_limit_opening_note`.
pub struct LimitOpeningNote;

impl PrintForm for LimitOpeningNote {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new("payroll.diia_limit_opening_note", TITLE)
            .document(DiiaLimitOpening::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, TITLE)?;
        let mut d = OrderData::new(TITLE, false);
        d.head = false;
        d.subtitle = format!(
            "з 01.01.{} до початку обліку в програмі ({})",
            chrono::Datelike::year(&doc.date),
            format::date(doc.date)
        );
        d.sections.push(json_of(&LimitNote {
            table: specialists(ctx, doc)?,
            note: NOTE,
        }));
        d.build(ctx, doc)
    }
}

/// The specialists of the note with their codes and contracts, the sums in a column over the total:
/// so the note is checked against додаток 4ДФ.
fn specialists(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Value> {
    let mut t = Table::new(vec![
        Col::center("№"),
        Col::text("Спеціаліст", 3),
        Col::center("РНОКПП"),
        Col::text("Вид договору", 2),
        Col::number("Дохід за ставкою ПДФО 5 %, грн"),
    ]);
    let mut total = Amount::ZERO;
    for (i, r) in doc.table_draft(ROWS).strict()?.into_iter().enumerate() {
        let (name, code, contract) = match r.employee {
            Some(e) => {
                let e = Employee::load(ctx, &e.id())?;
                (e.name, e.rnokpp, e.employment.label().to_string())
            }
            None => Default::default(),
        };
        if let Some(amount) = r.amount {
            total += amount;
        }
        t.row(vec![
            (i + 1).to_string(),
            name,
            code,
            contract,
            format::blank_or(r.amount, format::amount),
        ]);
    }
    t.bold_row(vec![
        String::new(),
        "Разом".to_string(),
        String::new(),
        String::new(),
        format::amount(total),
    ]);
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok(t.to_json())
}
