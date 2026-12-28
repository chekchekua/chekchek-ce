//! The checks of a v2 timesheet: every cell by itself, the cells of a day together (hours of
//! presence, absences, overtime), and the warnings about the posted documents.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use module_sdk_ledger::kernel::Hours;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use rust_decimal_macros::dec;

use super::cells::{
    Cell, Planner, StaffCache, T_CELLS, cell_label, code_of, source_of, unknown_code,
};
use super::{TimesheetCell, TimesheetHeader};
use crate::domain::text::fmt_date;
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::catalogs::time_code::{self, TIME_CODE, TimeBucket};
use crate::hr::queries::employment::Timeline;
use crate::hr::rules::notices::HrDocNotice as N;
use crate::payroll::ExtraKind;

/// The code of the idle time: its days are paid as whole ones.
const IDLE: &str = "П";

// not-a-norm: technical: a day has 24 hours (the upper bound of a day's hours)
const DAY_HOURS: Decimal = dec!(24);

/// Checks of a v2 timesheet («Перевірки»).
pub fn validate(
    ctx: &dyn module_sdk_ledger::PostingReads,
    doc: &Document,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let Some(period) = doc.header.read(TimesheetHeader::F.period)? else {
        return Ok(());
    };
    let planner = Planner::load(ctx, &doc.org, period)?;
    let mut cells = CellChecks {
        org: doc.org,
        period,
        planner: &planner,
        custom: custom_codes(ctx)?,
        staff: StaffCache::new(ctx, doc.org),
        seen: BTreeSet::new(),
    };

    let mut by_day: BTreeMap<(Id, NaiveDate), Vec<(usize, Cell)>> = BTreeMap::new();
    for (i, row) in doc.rows(T_CELLS).iter().enumerate() {
        if let Some(cell) = cells.check(i, row, errors)? {
            by_day
                .entry((cell.employee, cell.date))
                .or_default()
                .push((i, cell));
        }
    }

    for ((employee, date), day) in &by_day {
        if let Some((employee, timeline)) = cells.staff.of(employee)? {
            WorkDay {
                employee,
                timeline,
                date: *date,
                cells: day,
                planner: &planner,
            }
            .check(errors);
        }
    }

    Ok(())
}

/// The codes in the catalog «Види робочого часу»: the organization's own codes besides П-5.
fn custom_codes(ctx: &dyn module_sdk_ledger::PostingReads) -> Result<BTreeSet<String>> {
    if ctx.app().catalog_meta(TIME_CODE).is_none() {
        return Ok(BTreeSet::new());
    }
    Ok(ctx
        .catalog_items(TIME_CODE, None)?
        .into_iter()
        .map(|i| i.code)
        .collect())
}

/// The checks of the cells one by one.
struct CellChecks<'a> {
    org: Id,
    period: Period,
    planner: &'a Planner<'a>,
    custom: BTreeSet<String>,
    staff: StaffCache<'a>,
    /// The marks met so far: a code is entered once a day.
    seen: BTreeSet<(Id, NaiveDate, String)>,
}

impl CellChecks<'_> {
    /// Checks the cell of row `i`; the cell if it counts in its day, `None` if it has an error that
    /// leaves nothing to count or names no employee, day or code.
    fn check(&mut self, i: usize, row: &Row, errors: &mut Vec<FieldError>) -> Result<Option<Cell>> {
        let f = TimesheetCell::F;
        let (Some(employee), Some(date)) = (row.read(f.employee)?, row.read(f.date)?) else {
            return Ok(None);
        };
        let employee = employee.id();
        let code = code_of(row)?;
        let hours = row.read(f.hours)?;
        let found = self
            .staff
            .of(&employee)?
            .filter(|(e, _)| e.org == Some(self.org));
        let label = cell_label(found.map(|(e, _)| e.name.as_str()), date);
        let mut error = |field: &str, text: String| {
            errors.push(FieldError::new(cell_path(i, field), text));
        };

        if !self.period.contains(date) {
            error(
                f.date.name(),
                format!(
                    "{label}: день поза місяцем табеля {}",
                    self.period.label_ua()
                ),
            );
            return Ok(None);
        }
        if code.is_empty() {
            // A day cleared by hand (Delete in the grid) has no mark and nothing to count.
            if row.read(f.manual)? != Some(true) {
                error(
                    f.code.name(),
                    format!("{label}: вкажіть код виду часу або години"),
                );
            }
            return Ok(None);
        }
        let known = time_code::by_letter(&code);
        if known.is_none() && !self.custom.contains(&code) {
            error(f.code.name(), unknown_code(&label, &code));
            return Ok(None);
        }
        let Some((_, timeline)) = found else {
            error(
                f.employee.name(),
                format!("{label}: працівника не знайдено в організації"),
            );
            return Ok(None);
        };
        if !timeline.is_employed_on(date) {
            error(
                f.employee.name(),
                format!("{label}: працівник не працює в організації в цей день"),
            );
            return Ok(None);
        }
        if !self.seen.insert((employee, date, code.clone())) {
            error(
                f.code.name(),
                format!("{label}: код «{code}» уже є в цьому дні"),
            );
            return Ok(None);
        }

        if let Some(text) = hours_error(&code, known.map(|d| d.bucket), hours.map(Hours::value)) {
            error(f.hours.name(), format!("{label}: {text}"));
        }
        if let Some(text) = self.weekend_error(&code, date) {
            error(f.code.name(), format!("{label}: {text}"));
        }

        Ok(Some(Cell {
            employee,
            date,
            code,
            hours,
            manual: row.read_or_default(f.manual)?,
            source: source_of(row)?,
        }))
    }

    /// РВ only on a day off of the calendar (ст. 72 КЗпП); under martial law a public holiday is a
    /// working day (ст. 6 Закону № 2136-IX).
    fn weekend_error(&self, code: &str, date: NaiveDate) -> Option<String> {
        let cal = self.planner.cal();
        if code != "РВ" || !cal.is_working_day(date) {
            return None;
        }
        let why = if cal.is_martial(date) && cal.is_public_holiday(date) {
            " (святковий день під час воєнного стану робочий, ст. 6 Закону № 2136-IX)"
        } else {
            ""
        };
        Some(format!(
            "робочий день за календарем{why}: роботу в цей день позначають кодом «Р», а не «РВ»"
        ))
    }
}

/// The path of a field of the cell of row `i`.
fn cell_path(i: usize, field: &str) -> String {
    format!("{T_CELLS}[{i}].{field}")
}

/// What is wrong with the hours of a mark: presence needs hours, a vacation has none, and a day has
/// 24 of them. The hours of an absence are checked with its day ([`WorkDay::check_part_absence`]).
fn hours_error(code: &str, bucket: Option<TimeBucket>, hours: Option<Decimal>) -> Option<String> {
    match (bucket, hours) {
        (Some(b), h) if b.is_presence() && h.is_none_or(|h| h <= Decimal::ZERO) => {
            Some(format!("для коду «{code}» вкажіть години більше нуля"))
        }
        (_, Some(h)) if h < Decimal::ZERO || h > DAY_HOURS => {
            Some("години — від 0 до 24".to_string())
        }
        (Some(TimeBucket::Vacation), Some(h)) if h > Decimal::ZERO => {
            Some(format!("для неявки «{code}» години не вказують"))
        }
        _ => None,
    }
}

/// The marks of an employee's day, with the rows they stand in.
struct WorkDay<'a> {
    employee: &'a Employee,
    timeline: &'a Timeline,
    date: NaiveDate,
    cells: &'a [(usize, Cell)],
    planner: &'a Planner<'a>,
}

impl WorkDay<'_> {
    fn check(&self, errors: &mut Vec<FieldError>) {
        // The hours of presence: the additional marks (РН, ВЧ, НУ) are a part of them.
        let presence: Hours = self
            .cells
            .iter()
            .filter(|(_, c)| matches!(c.code.as_str(), "Р" | "РС" | "РВ"))
            .filter_map(|(_, c)| c.hours)
            .sum();
        if presence.value() > DAY_HOURS {
            errors.push(self.error(
                self.cells[0].0,
                TimesheetCell::F.hours.name(),
                format!(
                    "годин явки {} — більше 24 за добу",
                    presence.value().normalize()
                ),
            ));
        }
        self.check_absences(presence, errors);
        for (i, cell) in self.cells {
            match cell.code.as_str() {
                "РН" | "ВЧ" => self.check_part_of_presence(*i, cell, presence, errors),
                "НУ" => self.check_overtime(*i, cell, presence, errors),
                _ => {}
            }
        }
    }

    /// The error of the mark in row `i`, named by the employee and the day.
    fn error(&self, i: usize, field: &str, text: String) -> FieldError {
        FieldError::new(
            cell_path(i, field),
            format!("«{}» {}: {text}", self.employee.name, fmt_date(self.date)),
        )
    }

    /// One absence a day; together with work only by its hours, a part of the day.
    fn check_absences(&self, presence: Hours, errors: &mut Vec<FieldError>) {
        let field = TimesheetCell::F.code.name();
        // A custom code from the catalog is an absence.
        let absences: Vec<&(usize, Cell)> = self
            .cells
            .iter()
            .filter(|(_, c)| time_code::bucket_of(&c.code).is_none_or(TimeBucket::is_absence))
            .collect();
        if let [(_, first), (i, second), ..] = absences.as_slice() {
            errors.push(self.error(
                *i,
                field,
                format!(
                    "дві неявки в один день ({} і {}) — залиште одну",
                    first.code, second.code
                ),
            ));
        }
        if let Some((i, absence)) = absences.first() {
            self.check_part_absence(*i, absence, presence, errors);
        }
    }

    /// An absence takes a whole day or, next to the hours of work, its hours of the day: all the
    /// marks together are within the norm of the day (форма П-5: the hours of every code of the
    /// day). A whole day of a business trip («ВД 8») or of a code of the organization may name its
    /// hours; a whole day of another absence has none.
    fn check_part_absence(
        &self,
        i: usize,
        absence: &Cell,
        presence: Hours,
        errors: &mut Vec<FieldError>,
    ) {
        let f = TimesheetCell::F;
        let code = &absence.code;
        if code == "ІН" && (absence.hours.is_some() || !presence.is_positive()) {
            return;
        }
        let bucket = time_code::bucket_of(code);
        let whole_day =
            matches!(bucket, Some(TimeBucket::Vacation | TimeBucket::Away)) || code == IDLE;
        match absence.hours.filter(|h| h.is_positive()) {
            _ if presence.is_positive() && whole_day => errors.push(self.error(
                i,
                f.code.name(),
                format!("неявка «{code}» разом з годинами роботи — залиште одне"),
            )),
            None if presence.is_positive() => errors.push(self.error(
                i,
                f.code.name(),
                format!(
                    "неявка «{code}» разом з годинами роботи — вкажіть години неявки (частина дня) або залиште одне"
                ),
            )),
            None => {}
            Some(_) if !presence.is_positive() => {
                // The hours of a vacation are the error of the mark itself.
                if bucket != Some(TimeBucket::Absence) {
                    return;
                }
                let text = if whole_day {
                    format!("для неявки «{code}» години не вказують: вона займає цілий день")
                } else {
                    format!(
                        "для неявки «{code}» години вказують лише разом з годинами роботи цього дня: неявка на цілий день — без годин"
                    )
                };
                errors.push(self.error(i, f.hours.name(), text));
            }
            Some(hours) => errors.extend(self.over_the_norm(i, code, presence + hours)),
        }
    }

    /// The hours `marked` of work and of the absence `code` are more than the norm of the day.
    fn over_the_norm(&self, i: usize, code: &str, marked: Hours) -> Option<FieldError> {
        let norm = self
            .planner
            .day_hours(self.employee, self.timeline, self.date);
        if norm.is_some_and(|n| marked <= n) {
            return None;
        }
        let marked = marked.value().normalize();
        let text = match norm {
            Some(n) => format!(
                "годин роботи і неявки «{code}» разом {marked} — більше за норму дня {}",
                n.value().normalize()
            ),
            None => format!(
                "неявка «{code}» разом з годинами роботи ({marked} год), а робочих годин за графіком цього дня немає — залиште лише години роботи"
            ),
        };
        Some(self.error(i, TimesheetCell::F.hours.name(), text))
    }

    /// The night and evening hours are a part of the hours worked.
    fn check_part_of_presence(
        &self,
        i: usize,
        cell: &Cell,
        presence: Hours,
        errors: &mut Vec<FieldError>,
    ) {
        if let Some(hours) = cell.hours.filter(|h| *h > presence) {
            errors.push(self.error(
                i,
                TimesheetCell::F.hours.name(),
                format!(
                    "годин «{}» ({}) більше, ніж годин роботи ({})",
                    cell.code,
                    hours.value().normalize(),
                    presence.value().normalize()
                ),
            ));
        }
    }

    fn check_overtime(&self, i: usize, cell: &Cell, presence: Hours, errors: &mut Vec<FieldError>) {
        let field = TimesheetCell::F.code.name();
        let schedule = self
            .planner
            .schedules()
            .of(self.employee, self.timeline, self.date);
        if presence.value().is_zero() && !schedule.summarized {
            errors.push(self.error(
                i,
                field,
                "надурочні години без годин роботи в цей день допустимі лише при підсумованому обліку робочого часу (ст. 61 КЗпП)"
                    .to_string(),
            ));
        }

        // Under ст. 106 КЗпП, overtime is paid once: either by the document or by the timesheet.
        let paid_by_document = self.planner.extra_rows().iter().find(|x| {
            x.employee == self.employee.id
                && x.date == self.date
                && x.kind == Some(ExtraKind::Overtime)
        });
        if cell.source.is_none()
            && let Some(x) = paid_by_document
        {
            errors.push(FieldError::new(
                cell_path(i, field),
                format!(
                    // The kind with the number: a number alone named two kinds.
                    "Надурочні {} уже оформлено документом «Робота понад норму» {} — приберіть рядок або документ (ст. 106 КЗпП: оплата один раз)",
                    fmt_date(self.date),
                    x.number
                ),
            ));
        }
    }
}

/// Warnings of a v2 timesheet: an absence that the posted documents do not have (or a working
/// day during a posted absence), and the days with fewer hours marked than the norm of the day.
pub fn warnings(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Notice>> {
    let mut out = codes_beside_documents(ctx, doc)?;
    out.extend(unmarked_hours(ctx, doc)?);
    Ok(out)
}

// not-a-norm: technical: how many days of an employee a warning names, so the message stays short
const DAYS_NAMED: usize = 5;

/// The days worked in part without a mark for the rest of the day, an employee a warning: the
/// salary counts such a day by its hours, so the hours not marked are not paid.
fn unmarked_hours(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    let Some(p) = doc.header.read(TimesheetHeader::F.period)? else {
        return Ok(out);
    };
    let planner = Planner::load(ctx, &doc.org, p)?;
    let mut staff = StaffCache::new(ctx, doc.org);
    // The hours of work and of the absences of each day.
    let mut marked: BTreeMap<(Id, NaiveDate), (Hours, Hours)> = BTreeMap::new();
    for c in super::cells::read_cells(doc)? {
        let Some(hours) = c.hours else {
            continue;
        };
        let day = marked.entry((c.employee, c.date)).or_default();
        if matches!(c.code.as_str(), "Р" | "РС") {
            day.0 += hours;
        } else if !c.add_on() {
            day.1 += hours;
        }
    }

    let mut short: Vec<(Id, Vec<String>)> = Vec::new();
    for ((employee, date), (work, absent)) in marked {
        let Some((emp, tl)) = staff.of(&employee)? else {
            continue;
        };
        if !work.is_positive() || planner.schedules().of(emp, tl, date).summarized {
            continue;
        }
        let sum = work + absent;
        let Some(norm) = planner.day_hours(emp, tl, date).filter(|n| sum < *n) else {
            continue;
        };
        let text = format!(
            "{}: за графіком {} год, відмічено {}",
            fmt_date(date),
            norm.value().normalize(),
            sum.value().normalize()
        );
        match short.last_mut().filter(|(e, _)| *e == employee) {
            Some((_, days)) => days.push(text),
            None => short.push((employee, vec![text])),
        }
    }

    for (employee, days) in short {
        let Some((emp, _)) = staff.of(&employee)? else {
            continue;
        };
        let more = days.len().saturating_sub(DAYS_NAMED);
        let mut named = days[..days.len() - more].join("; ");
        if more > 0 {
            named.push_str(&format!("; ще днів: {more}"));
        }
        out.push(Notice::on(
            N::TimesheetDayHoursUnmarked,
            FieldError::new(
                T_CELLS,
                format!(
                    "«{}» {named}. День увійде в оклад часткою — за відміченими годинами роботи. Відмітьте решту годин кодом неявки або виправте години",
                    emp.name
                ),
            ),
        ));
    }
    Ok(out)
}

/// The marks that differ from the posted documents of absences.
fn codes_beside_documents(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    let Some(p) = doc.header.read(TimesheetHeader::F.period)? else {
        return Ok(out);
    };
    let f = TimesheetCell::F;
    let planner = Planner::load(ctx, &doc.org, p)?;
    let mut staff = StaffCache::new(ctx, doc.org);
    for (i, r) in doc.rows(T_CELLS).iter().enumerate() {
        let (Some(employee), Some(date)) = (r.read(f.employee)?, r.read(f.date)?) else {
            continue;
        };
        // Takes the code as stored, not trimmed.
        let code = r
            .read(f.code)?
            .map_or_else(String::new, |c| c.code().to_string());
        let Some((emp, tl)) = staff.of(&employee.id())? else {
            continue;
        };
        let planned = planner.day(emp, tl, date);
        let Some(absence) = planned
            .iter()
            .find(|c| c.source.is_some() && !c.add_on() && c.hours.is_none())
        else {
            continue;
        };
        let is_work = time_code::by_letter(&code).is_some_and(|d| d.bucket.is_presence());
        if is_work || absence.code != code {
            out.push(Notice::on(
                N::TimesheetCodeDiffersDocument,
                FieldError::new(
                    cell_path(i, f.code.name()),
                    format!(
                        "«{}» {}: у табелі «{code}», а за проведеним документом — «{}»",
                        emp.name,
                        fmt_date(date),
                        absence.code
                    ),
                ),
            ));
        }
    }

    Ok(out)
}
