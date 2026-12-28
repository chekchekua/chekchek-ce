//! `hr.business_trip_order` — «Наказ про направлення у відрядження», document `hr.business_trip`.
//!
//! There is no standard form: it has the mandatory details of ст. 9 Закону № 996-XIV and ДСТУ
//! 4163:2020; the layout carries «(перевірити)» in its subtitle.

use crate::domain::text::OrBlank;
use crate::hr::print::common::data_value;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::{
    data,
    data::{Align, Col, Table},
};
use module_sdk_ledger::typed::TypedRow;
use serde::Serialize;

use crate::hr::documents::business_trip::{
    BUSINESS_TRIP, BusinessTripHeader, T_TRAVELLERS, TravellerRow,
};
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::print::common::{
    FREE_FORM, executor, hr_officer, item_name, position_on, unverified,
};
use crate::payroll::{AVG_BY_SALARY, traced};
use crate::print::common::{
    accountant_signatures, expect_document, head_signature, hryvnias, org_block, source,
};

/// A traveller's average earnings calculation in the data of the order.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct TravellerCalc {
    name: Value,
    months: Value,
    lines: Vec<Value>,
    note: String,
}

/// The calculation of the pay for the trip days of the traveller in row `i`, taken from the stored
/// explanation of the printed version (the average of 2 months and the pay based on it: ст. 121
/// КЗпП, Порядок № 100 п. 2, 8). `None` without the explanation, and the order then prints without
/// the calculation.
fn traveller_calc(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    i: usize,
    name: &str,
) -> Result<Option<Value>> {
    let (Some(avg), Some(amount)) = (
        traced::cell(ctx, doc, T_TRAVELLERS, i, TravellerRow::F.avg_daily.name())?,
        traced::cell(ctx, doc, T_TRAVELLERS, i, TravellerRow::F.amount.name())?,
    ) else {
        return Ok(None);
    };
    let app = ctx.app();
    let mut lines = vec![json!(["Розрахунковий період", traced::base_period(&avg)])];
    if let Value::Array(l) = traced::average_lines(app, &avg) {
        lines.extend(l);
    }
    let paid = amount.result().decimal().ok_or_else(|| {
        Error::internal("розрахунок оплати днів відрядження: результат — не сума")
    })?;
    lines.push(json!([
        format!(
            "Оплата днів відрядження: {}",
            traced::formula_only(app, &amount)
        ),
        hryvnias(Amount::new(paid))
    ]));
    let note = [
        traced::reasons_note(app, &avg),
        traced::reasons_note(app, &amount),
        traced::norms_text(app, &[&avg, &amount], doc.date),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" ");
    Ok(Some(data_value(&TravellerCalc {
        name: json!(name),
        months: if avg.reason(AVG_BY_SALARY).is_some() {
            Value::Null
        } else {
            // saturate: an explanation without a table of months prints none
            traced::months_table(app, &avg).unwrap_or(Value::Null)
        },
        lines,
        note,
    })))
}

pub const BUSINESS_TRIP_ORDER: &str = "hr.business_trip_order";

const BUSINESS_TRIP_TEMPLATE: &str =
    include_str!("../../../../../templates/business_trip_order.typ");

/// The travellers of the order.
struct Travellers {
    table: Value,
    calculations: Vec<Value>,
    /// ч. 3 ст. 121 КЗпП: the points of departure and of return of the remote workers.
    notes: Vec<String>,
}

fn travellers(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Travellers> {
    let mut t = Table::new(vec![
        Col::fixed("№ з/п", 8, Align::Center),
        Col::text("Прізвище, ім'я, по батькові", 3),
        Col::fixed("Табель\u{ad}ний номер", 13, Align::Center),
        Col::text("Посада (професія)", 2),
        Col::fixed("З", 17, Align::Center),
        Col::fixed("По", 17, Align::Center),
        Col::fixed("Кален\u{ad}дарних днів", 13, Align::Right),
        Col::fixed("Аванс, грн", 20, Align::Right),
        Col::fixed("Ознайомлений (підпис)", 22, Align::Center),
    ])
    .size(80)
    .numbers();

    // A draft prints too: the fields are read one by one.
    let f = TravellerRow::F;
    let mut n = 0;
    let mut calculations = Vec::new();
    let mut notes = Vec::new();
    for (i, r) in doc.rows(T_TRAVELLERS).iter().enumerate() {
        let Some(employee) = r.read(f.employee)? else {
            continue;
        };
        n += 1;
        let emp = Employee::load(ctx, &employee.id())?;
        // saturate: a trip without its own start is from the date of the order
        let from = r.read(f.from)?.unwrap_or(doc.date);
        if r.read(f.remote)? == Some(true) {
            notes.push(remote_points(r, &emp.name)?);
        }
        calculations.extend(traveller_calc(ctx, doc, i, &emp.name)?);
        let days = r.read(f.days)?.map(|d| d.get().to_string());
        let advance = r.read(f.advance)?.filter(|a| a.is_positive());
        t.row(vec![
            n.to_string(),
            emp.name.clone(),
            emp.code.clone(),
            position_on(ctx, &doc.org, &emp, from)?,
            format::date(from),
            r.read(f.to)?.map(format::date).or_blank(),
            days.or_blank(),
            advance.map(format::amount).or_blank(),
            String::new(),
        ]);
    }
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok(Travellers {
        table: t.to_json(),
        calculations,
        notes,
    })
}

/// The points of departure and of return of a remote worker; a draft prints a blank point as an
/// empty slot of the line.
fn remote_points(r: &Row, name: &str) -> Result<String> {
    let f = TravellerRow::F;
    // saturate: a draft prints a blank point as an empty slot of the line
    let point = |v: Option<String>| v.unwrap_or_else(|| "—".to_string());
    Ok(format!(
        "{name}. Пункт відправлення / повернення: {} / {} (ч. 3 ст. 121 КЗпП).",
        point(r.read(f.departure_point)?),
        point(r.read(f.return_point)?)
    ))
}

/// «Наказ про направлення у відрядження».
pub struct BusinessTripOrder;

/// The data for the business trip order template.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct BusinessTripOrderData {
    frame: Value,
    org: Value,
    number: String,
    date: String,
    subtitle: String,
    kind: String,
    rows: Value,
    destination: String,
    host: String,
    purpose: String,
    financing: String,
    pay: String,
    basis: String,
    head: Value,
    calc: Vec<Value>,
    calc_signatures: Value,
    signatures: [Value; 2],
}

impl PrintForm for BusinessTripOrder {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(BUSINESS_TRIP_ORDER, "Наказ про направлення у відрядження")
            .document(BUSINESS_TRIP)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let title = "Наказ про направлення у відрядження";
        let doc = expect_document(input, title)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = BusinessTripHeader::F;
        let Travellers {
            table,
            calculations,
            mut notes,
        } = travellers(ctx, doc)?;
        notes.push("За працівниками на час відрядження зберігається місце роботи (посада); оплата праці — не нижче середнього заробітку (ст. 121 КЗпП). Добові, проїзд і проживання відшкодовуються за авансовим звітом.".to_string());
        let host = item_name(ctx, doc.header.read(h.host)?.map(|r| r.id()))?;
        let data = data_value(&BusinessTripOrderData {
            frame: data::document_frame(ctx, doc, title),
            org: org_block(&org),
            number: doc.number.clone(),
            date: format::date(doc.date),
            subtitle: unverified(FREE_FORM),
            kind: format::in_sentence(&doc.header.read(h.trip_kind)?.map(|k| k.label()).or_blank()),
            rows: table,
            destination: doc.header.read_or_default(h.destination)?,
            host,
            purpose: doc.header.read_or_default(h.purpose)?,
            financing: doc.header.read_or_default(h.financing)?,
            pay: notes.join(" "),
            basis: doc.header.read_or_default(h.basis)?,
            head: head_signature(&org),
            calc_signatures: if calculations.is_empty() {
                Value::Null
            } else {
                accountant_signatures(&org)
            },
            calc: calculations,
            signatures: [
                executor(ctx, "Виконавець"),
                hr_officer(ctx, &doc.org, doc.date, "Працівник кадрової служби")?,
            ],
        });
        Ok(source(
            BUSINESS_TRIP_TEMPLATE,
            data,
            data::document_file_name(title, doc),
        ))
    }
}
