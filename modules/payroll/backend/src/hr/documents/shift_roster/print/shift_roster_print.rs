//! `hr.shift_roster_print` — «Графік змінності», document `hr.shift_roster`, landscape. There is no
//! standard form (ст. 58 КЗпП: the employer approves the roster and brings it to the employees not
//! later than a month before it takes effect); it is marked «(перевірити)».
//!
//! A grid of employees × days of the month: the start of the shift on the first line of a cell and
//! its hours on the second; the totals for the month (shifts, hours, including the night hours of
//! ст. 54 КЗпП and the evening hours of the policy); then the list of the employees with places for
//! their signature of acknowledgement and its date.

use std::collections::BTreeMap;

use crate::domain::text::OrBlank;
use crate::hr::print::common::data_value;
use chrono::{Datelike, NaiveDate, Weekday};
use module_sdk_ledger::kernel::Hours;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{data, format};
use module_sdk_ledger::typed::TypedRow;
use serde::Serialize;

use crate::hr::documents::shift_roster::{SHIFT_ROSTER, ShiftCell, ShiftRosterHeader, T_CELLS};
use crate::hr::model::calendar::days;
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::print::common::{approve, executor, hr_officer, item_name, position_on, unverified};
use crate::print::common::{date_quoted, expect_document, org_block, source};

pub const SHIFT_ROSTER_PRINT: &str = "hr.shift_roster_print";

const TEMPLATE: &str = include_str!("../../../../../templates/shift_roster.typ");

fn hours_text(h: Hours) -> String {
    format::decimal(h.value().normalize(), 0, 2)
}

fn blank_zero(h: Hours) -> String {
    if h.is_zero() {
        String::new()
    } else {
        hours_text(h)
    }
}

/// Shifts of one employee.
#[derive(Default)]
struct Line {
    starts: BTreeMap<u32, String>,
    hours: BTreeMap<u32, Hours>,
    night: Hours,
    evening: Hours,
}

/// The shifts of each employee in month `p`, in the order of the first row of the document.
fn roster_lines(doc: &Document, p: Period) -> Result<Vec<(Id, Line)>> {
    let c = ShiftCell::F;
    let mut lines: Vec<(Id, Line)> = Vec::new();
    for r in doc.rows(T_CELLS) {
        let (Some(emp), Some(date)) = (r.read(c.employee)?, r.read(c.date)?) else {
            continue;
        };
        if Period::of(date) != p {
            continue;
        }
        let emp = emp.id();
        let at = match lines.iter().position(|(id, _)| *id == emp) {
            Some(at) => at,
            None => {
                lines.push((emp, Line::default()));
                lines.len() - 1
            }
        };
        let line = &mut lines[at].1;
        let day = date.day();
        if let Some(start) = r.read(c.start)? {
            line.starts.insert(day, start);
        }
        *line.hours.entry(day).or_insert(Hours::ZERO) += r.read_or_default(c.hours)?;
        line.night += r.read_or_default(c.night_hours)?;
        line.evening += r.read_or_default(c.evening_hours)?;
    }
    Ok(lines)
}

/// «Графік змінності».
pub struct ShiftRosterPrint;

/// A roster row in the template data.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct RosterLine {
    n: String,
    name: String,
    tab_number: String,
    position: String,
    starts: Vec<String>,
    hours: Vec<String>,
    shifts: String,
    total: String,
    night: String,
    evening: String,
}

/// The data for the shift roster template.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct ShiftRosterData {
    frame: Value,
    org: Value,
    approve: Value,
    number: String,
    date: String,
    subtitle: String,
    period: String,
    schedule: String,
    division: String,
    days: Vec<String>,
    weekend: Vec<bool>,
    rows: Vec<Value>,
    total_shifts: String,
    total_hours: String,
    ack: Vec<Value>,
    notice: String,
    signatures: [Value; 2],
}

impl PrintForm for ShiftRosterPrint {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(SHIFT_ROSTER_PRINT, "Графік змінності")
            .document(SHIFT_ROSTER)
            .default_form()
            .landscape()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, "Графік змінності")?;
        let title = "Графік змінності";
        let h = ShiftRosterHeader::F;
        let p = doc.header.read_req(h.period)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let month_days: Vec<NaiveDate> = days(p.first_day(), p.last_day()).collect();
        let mut rows = Vec::new();
        let mut ack = Vec::new();
        let (mut total_hours, mut total_shifts) = (Hours::ZERO, 0usize);
        for (i, (id, l)) in roster_lines(doc, p)?.into_iter().enumerate() {
            let emp = Employee::load(ctx, &id)?;
            let n = (i + 1).to_string();
            let hours: Hours = l.hours.values().copied().sum();
            let shifts = l.hours.values().filter(|h| !h.is_zero()).count();
            total_hours += hours;
            total_shifts += shifts;
            let of_days = |cell: &dyn Fn(u32) -> String| -> Vec<String> {
                month_days.iter().map(|d| cell(d.day())).collect()
            };
            rows.push(data_value(&RosterLine {
                n: n.clone(),
                // The full name, as the column «П.І.Б.» of the timesheet П-5.
                name: emp.name.clone(),
                tab_number: emp.code.clone(),
                position: position_on(ctx, &doc.org, &emp, p.last_day())?,
                starts: of_days(&|day| l.starts.get(&day).cloned().or_blank()),
                hours: of_days(&|day| l.hours.get(&day).map(|h| blank_zero(*h)).or_blank()),
                shifts: shifts.to_string(),
                total: hours_text(hours),
                night: blank_zero(l.night),
                evening: blank_zero(l.evening),
            }));
            ack.push(json!([n, emp.name, emp.code, "", ""]));
        }
        let mut frame = data::document_frame(ctx, doc, title);
        frame["landscape"] = json!(true);
        let schedule = item_name(ctx, doc.header.read(h.work_schedule)?.map(|r| r.id()))?;
        let division = item_name(ctx, doc.header.read(h.division)?.map(|r| r.id()))?;
        let data = data_value(&ShiftRosterData {
            frame,
            org: org_block(&org),
            approve: approve(&org),
            number: doc.number.clone(),
            date: format::date(doc.date),
            subtitle: unverified("Довільна форма (ст. 58 КЗпП)"),
            period: format::period(p),
            schedule,
            division,
            days: month_days.iter().map(|d| d.day().to_string()).collect(),
            weekend: month_days
                .iter()
                .map(|d| matches!(d.weekday(), Weekday::Sat | Weekday::Sun))
                .collect(),
            rows,
            total_shifts: total_shifts.to_string(),
            total_hours: hours_text(total_hours),
            ack,
            notice: format!(
                "Графік доводиться до відома працівників не пізніше ніж за місяць до введення в дію (ст. 58 КЗпП): до {}.",
                date_quoted(dates::add_months(p.first_day(), -1))
            ),
            signatures: [
                executor(ctx, "Склав"),
                hr_officer(ctx, &doc.org, doc.date, "Працівник кадрової служби")?,
            ],
        });
        Ok(source(TEMPLATE, data, data::document_file_name(title, doc)))
    }
}
