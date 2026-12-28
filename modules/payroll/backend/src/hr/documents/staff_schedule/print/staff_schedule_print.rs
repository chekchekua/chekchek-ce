//! `hr.staff_schedule_print` — «Штатний розпис» and, for `kind = change`, «Зміни до штатного
//! розпису», document `hr.staff_schedule`.
//!
//! The model form of a staffing table is not mandatory (додаток 4 до наказу Мін'юсту від 09.07.2026
//! № 1860/5, minjust.gov.ua/n/22750, checked against the original on 05.11.2026: all its columns
//! are here, and the allowances are extra). Columns: № з/п, the division and the position, the code
//! in the classifier of professions (ДК 003), staff units, the salary, the allowances
//! (`allowance` + `salary × allowancePercent / 100` per unit) and the monthly fund
//! (`units × (salary + allowances)`, the same as in the document); subtotals by division and the
//! total. The changes list only the positions that differ from the staffing table previously in
//! force (added, removed, changed), with the columns «було / стало».

use std::collections::{BTreeMap, BTreeSet};

use crate::domain::text::OrBlank;
use crate::hr::print::common::data_value;
use chrono::NaiveDate;
use module_sdk_ledger::kinds::Division;
use module_sdk_ledger::people::position::{Position, PositionData};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::{
    data,
    data::{Align, Col, Table},
};
use module_sdk_ledger::typed::{Ref, TypedRow};
use rust_decimal_macros::dec;
use serde::Serialize;

use crate::hr::documents::staff_schedule::{
    STAFF_SCHEDULE, StaffScheduleHeader, StaffScheduleKind, StaffUnitRow, StaffUnits, T_UNITS,
};
use crate::hr::print::common::{approve, executor, hr_officer};
use crate::hr::queries::staffing::StaffRow;
use crate::hr::registers::hr_staff_schedule::STAFF_REGISTER;
use crate::print::common::{date_quoted, expect_document, source};

pub const STAFF_SCHEDULE_PRINT: &str = "hr.staff_schedule_print";

const TEMPLATE: &str = include_str!("../../../../../templates/staff_schedule.typ");

/// A position of a staffing table as printed.
#[derive(Debug, Clone, PartialEq)]
struct Unit {
    division: Ref<Division>,
    position: Ref<Position>,
    units: StaffUnits,
    salary: Amount,
    /// Allowances per unit, hryvnias.
    allowances: Amount,
    fund: Amount,
    note: String,
}

fn units_of(doc: &Document) -> Result<Vec<Unit>> {
    let f = StaffUnitRow::F;
    let mut out = Vec::new();
    for r in doc.rows(T_UNITS) {
        let (Some(division), Some(position)) = (r.read(f.division)?, r.read(f.position)?) else {
            continue;
        };
        let units = r.read_or_default(f.units)?;
        let row = StaffRow {
            division,
            position,
            units: StaffUnits::new(units.value()),
            salary: r.read_or_default(f.salary)?,
            allowance: r.read_or_default(f.allowance)?,
            allowance_percent: r.read_or_default(f.allowance_percent)?,
        };
        out.push(Unit {
            division,
            position,
            units,
            salary: row.salary,
            allowances: Amount::new(
                row.allowance.decimal()
                    + row.salary.decimal() * row.allowance_percent.value() / dec!(100),
            ),
            fund: row.monthly_fund(),
            note: r.read_or_default(f.note)?,
        });
    }
    Ok(out)
}

/// The staffing table in force on `date` before the document (another posted one).
fn previous(ctx: &ReadCtx<'_>, doc: &Document, date: NaiveDate) -> Result<Option<Document>> {
    let records = ctx.info_history(
        STAFF_REGISTER,
        Some(&doc.org),
        &[crate::hr::registers::hr_staff_schedule::StaffScope::Org.code()],
    )?;
    let Some(rec) = records
        .iter()
        .filter(|r| r.period <= date && r.recorder.as_ref() != Some(&doc.id))
        .max_by_key(|r| r.period)
    else {
        return Ok(None);
    };
    match rec.recorder {
        Some(id) => Ok(Some(ctx.document(&id)?)),
        None => Ok(None),
    }
}

fn units_text(u: StaffUnits) -> String {
    format::decimal(u.value().normalize(), 0, 2)
}

/// Names of the catalog items, cached.
struct Names<'c, 'a> {
    ctx: &'c ReadCtx<'a>,
    names: BTreeMap<Id, (String, String)>,
}

impl Names<'_, '_> {
    /// Name and classifier code (`classifierCode` of a position).
    fn get(&mut self, id: Id) -> Result<(String, String)> {
        if let Some(n) = self.names.get(&id) {
            return Ok(n.clone());
        }
        let n = match self.ctx.catalog_item_opt(&id)? {
            Some(i) => (
                i.name.clone(),
                i.data.read_or_default(PositionData::F.classifier_code)?,
            ),
            None => (String::new(), String::new()),
        };
        self.names.insert(id, n.clone());
        Ok(n)
    }
}

fn full_table(names: &mut Names<'_, '_>, units: &[Unit]) -> Result<(Table, StaffUnits, Amount)> {
    let mut t = Table::new(vec![
        Col::fixed("№ з/п", 9, Align::Center),
        Col::text("Назва структурного підрозділу та посади", 4),
        Col::fixed("Код за КП", 16, Align::Center),
        Col::fixed("Кількість штатних одиниць", 18, Align::Right),
        Col::fixed("Посадовий оклад, грн", 22, Align::Right),
        Col::fixed("Надбавки, доплати, грн", 22, Align::Right),
        Col::fixed("Фонд заробітної плати на місяць, грн", 26, Align::Right),
        Col::text("Примітка", 1),
    ])
    .size(75)
    .numbers();
    let mut by_division: BTreeMap<(String, Id), Vec<&Unit>> = BTreeMap::new();
    for u in units {
        let name = names.get(u.division.id())?.0;
        by_division
            .entry((name, u.division.id()))
            .or_default()
            .push(u);
    }
    let (mut total_units, mut total_fund) = (StaffUnits::ZERO, Amount::ZERO);
    let mut n = 0;
    for ((division, _), list) in &by_division {
        t.level_row(0, true, vec![String::new(), division.clone()]);
        let (mut du, mut df) = (StaffUnits::ZERO, Amount::ZERO);
        for u in list {
            n += 1;
            let (position, code) = names.get(u.position.id())?;
            du += u.units;
            df += u.fund;
            t.level_row(
                1,
                false,
                vec![
                    n.to_string(),
                    position,
                    code,
                    units_text(u.units),
                    format::amount(u.salary),
                    format::amount_or_blank(u.allowances),
                    format::amount(u.fund),
                    u.note.clone(),
                ],
            );
        }
        t.level_row(
            1,
            true,
            vec![
                String::new(),
                "Разом за підрозділом".into(),
                String::new(),
                units_text(du),
                String::new(),
                String::new(),
                format::amount(df),
            ],
        );
        total_units += du;
        total_fund += df;
    }
    t.bold_row(vec![
        String::new(),
        "Усього".into(),
        String::new(),
        units_text(total_units),
        String::new(),
        String::new(),
        format::amount(total_fund),
    ]);
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok((t, total_units, total_fund))
}

/// The columns of the changes: every value «було» and «стало».
fn change_columns() -> Table {
    Table::new(vec![
        Col::fixed("№ з/п", 9, Align::Center),
        Col::text("Структурний підрозділ, посада", 4),
        Col::fixed("Код за КП", 15, Align::Center),
        Col::fixed("було", 15, Align::Right),
        Col::fixed("стало", 15, Align::Right),
        Col::fixed("було", 21, Align::Right),
        Col::fixed("стало", 21, Align::Right),
        Col::fixed("було", 19, Align::Right),
        Col::fixed("стало", 19, Align::Right),
        Col::fixed("було", 23, Align::Right),
        Col::fixed("стало", 23, Align::Right),
        Col::text("Зміна", 1),
    ])
    .header_groups(vec![
        None,
        None,
        None,
        Some("Штатних одиниць".into()),
        Some("Штатних одиниць".into()),
        Some("Посадовий оклад, грн".into()),
        Some("Посадовий оклад, грн".into()),
        Some("Надбавки, доплати, грн".into()),
        Some("Надбавки, доплати, грн".into()),
        Some("Фонд на місяць, грн".into()),
        Some("Фонд на місяць, грн".into()),
        None,
    ])
    .size(75)
    .numbers()
}

/// The positions that differ between two staffing tables, with their number.
fn change_table(
    names: &mut Names<'_, '_>,
    before: &[Unit],
    after: &[Unit],
) -> Result<(Table, usize)> {
    let mut t = change_columns();
    let key = |u: &Unit| (u.division, u.position);
    let old: BTreeMap<_, &Unit> = before.iter().map(|u| (key(u), u)).collect();
    let new: BTreeMap<_, &Unit> = after.iter().map(|u| (key(u), u)).collect();
    let keys: BTreeSet<_> = old.keys().chain(new.keys()).copied().collect();
    let mut lines: Vec<(String, String, Vec<String>)> = Vec::new();
    let (mut fund_was, mut fund_now) = (Amount::ZERO, Amount::ZERO);
    for k in keys {
        let (a, b) = (old.get(&k), new.get(&k));
        let same = matches!((a, b), (Some(a), Some(b))
            if a.units == b.units && a.salary == b.salary && a.allowances == b.allowances);
        if same {
            continue;
        }
        let (division, _) = names.get(k.0.id())?;
        let (position, code) = names.get(k.1.id())?;
        let change = match (a, b) {
            (None, _) => "введено посаду",
            (_, None) => "виключено посаду",
            _ => "змінено",
        };
        let cell = |u: Option<&&Unit>, f: fn(&Unit) -> String| u.map(|u| f(u)).or_blank();
        if let Some(a) = a {
            fund_was += a.fund;
        }
        if let Some(b) = b {
            fund_now += b.fund;
        }
        lines.push((
            division.clone(),
            position.clone(),
            vec![
                code,
                cell(a, |u| units_text(u.units)),
                cell(b, |u| units_text(u.units)),
                cell(a, |u| format::amount(u.salary)),
                cell(b, |u| format::amount(u.salary)),
                cell(a, |u| format::amount_or_blank(u.allowances)),
                cell(b, |u| format::amount_or_blank(u.allowances)),
                cell(a, |u| format::amount(u.fund)),
                cell(b, |u| format::amount(u.fund)),
                change.to_string(),
            ],
        ));
    }
    lines.sort_by_cached_key(|l| {
        (
            module_sdk_ledger::catalog::uk_sort_key(&l.0),
            module_sdk_ledger::catalog::uk_sort_key(&l.1),
        )
    });
    for (i, (division, position, rest)) in lines.iter().enumerate() {
        let mut cells = vec![(i + 1).to_string(), format!("{division}, {position}")];
        cells.extend(rest.iter().cloned());
        t.row(cells);
    }
    t.bold_row(vec![
        String::new(),
        "Разом за змінами".into(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        String::new(),
        format::amount(fund_was),
        format::amount(fund_now),
    ]);
    t.fit_width(data::LANDSCAPE_WIDTH_MM);
    Ok((t, lines.len()))
}

/// What the form prints between its header and the signatures.
struct Content {
    table: Value,
    summary: Vec<Value>,
    /// The staffing table that the changes are to; blank for a whole one.
    previous: String,
}

fn whole_schedule(names: &mut Names<'_, '_>, units: &[Unit]) -> Result<Content> {
    let (table, headcount, fund) = full_table(names, units)?;
    Ok(Content {
        table: table.to_json(),
        summary: vec![
            json!(["Штатна чисельність, одиниць", units_text(headcount)]),
            json!(["Місячний фонд заробітної плати, грн", format::amount(fund)]),
        ],
        previous: String::new(),
    })
}

/// The positions that differ from the staffing table previously in force.
fn changes(
    names: &mut Names<'_, '_>,
    previous: Option<&Document>,
    units: &[Unit],
) -> Result<Content> {
    let before = match previous {
        Some(p) => units_of(p)?,
        None => Vec::new(),
    };
    let (table, changed) = change_table(names, &before, units)?;
    let headcount = |v: &[Unit]| units_text(v.iter().map(|u| u.units).sum::<StaffUnits>());
    let fund = |v: &[Unit]| format::amount(v.iter().map(|u| u.fund).sum());
    let previous = match previous {
        Some(p) => format!(
            "до штатного розпису {} від {}, що діє з {}",
            p.number,
            format::date(p.date),
            p.header
                .read(StaffScheduleHeader::F.effective_date)?
                .map(format::date)
                .or_blank()
        ),
        None => "чинного штатного розпису на цю дату немає: усі посади — нові".into(),
    };
    Ok(Content {
        table: table.to_json(),
        summary: vec![
            json!(["Змінено позицій", changed.to_string()]),
            json!([
                "Штатних одиниць за розписом: було / стало",
                format!("{} / {}", headcount(&before), headcount(units))
            ]),
            json!([
                "Місячний фонд за розписом, грн: було / стало",
                format!("{} / {}", fund(&before), fund(units))
            ]),
        ],
        previous,
    })
}

/// «Штатний розпис» / «Зміни до штатного розпису».
pub struct StaffSchedulePrint;

/// The data for the staffing table template.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct StaffScheduleData {
    frame: Value,
    /// The party whole: the head of the form names it by its status in law.
    org: Party,
    approve: Value,
    title: String,
    subtitle: String,
    number: String,
    date: String,
    effective: String,
    previous: String,
    table: Value,
    summary: Vec<Value>,
    basis: String,
    signatures: [Value; 3],
}

impl PrintForm for StaffSchedulePrint {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(STAFF_SCHEDULE_PRINT, "Штатний розпис")
            .document(STAFF_SCHEDULE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, "Штатний розпис")?;
        let h = StaffScheduleHeader::F;

        // A blank kind prints the full table.
        let change = doc.header.read(h.kind)? == Some(StaffScheduleKind::Change);
        let title = if change {
            "Зміни до штатного розпису"
        } else {
            "Штатний розпис"
        };
        let org = ctx.organization(&doc.org, doc.date)?;
        let effective = doc.header.read_req(h.effective_date)?;
        let units = units_of(doc)?;
        let mut names = Names {
            ctx,
            names: BTreeMap::new(),
        };
        let mut frame = data::document_frame(ctx, doc, title);
        if change {
            frame["landscape"] = json!(true);
        }
        let content = if change {
            let previous = previous(ctx, doc, effective)?;
            changes(&mut names, previous.as_ref(), &units)?
        } else {
            whole_schedule(&mut names, &units)?
        };
        let data = data_value(&StaffScheduleData {
            frame,
            org: org.clone(),
            approve: approve(&org),
            title: title.to_uppercase(),
            subtitle: "Примірна форма — додаток 4 до наказу Мін'юсту від 09.07.2026 № 1860/5"
                .to_string(),
            number: doc.number.clone(),
            date: format::date(doc.date),
            effective: date_quoted(effective),
            previous: content.previous,
            table: content.table,
            summary: content.summary,
            basis: doc.header.read_or_default(h.basis)?,
            signatures: [
                executor(ctx, "Склав"),
                hr_officer(ctx, &doc.org, doc.date, "Працівник кадрової служби")?,
                data::accountant_signature("", &org),
            ],
        });
        Ok(source(TEMPLATE, data, data::document_file_name(title, doc)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_are_printed_with_quarters() {
        assert_eq!(units_text(StaffUnits::new(dec!(1.50))), "1,5");
        assert_eq!(units_text(StaffUnits::new(dec!(0.75))), "0,75");
        assert_eq!(units_text(StaffUnits::new(dec!(2))), "2");
    }
}
