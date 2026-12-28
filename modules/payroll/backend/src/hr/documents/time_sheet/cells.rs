//! Timesheet v2: the table `cells` of the document `hr.time_sheet` has one row per employee, day
//! and П-5 code, with the hours. The table `rows` becomes read-only and is recalculated from the
//! cells (worked days and hours, ВЧ / РН / НУ / РВ, absences, the norm of the schedule). A posted
//! v2 timesheet writes the turnover register `hr.worked_time` (one movement per cell, on its day);
//! the salary still takes the days of Р / РС / РВ.
//!
//! A v1 timesheet (`rows.workedDays` without cells) is read and recalculated the v1 way, and its
//! rows are never rewritten.
//!
//! In `deviations` mode only the deviations are entered. The other days are taken from the schedule
//! in memory (recalc, posting, print, matrix) and never written into the document.

use crate::hr::model::work_rate::WorkRate;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::NaiveDate;
use module_sdk_ledger::document::{
    fill,
    fill::{FilledTable, Generated, RowKey},
};
use module_sdk_ledger::prelude::*;

use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::kernel::{Hours, WorkingDays};
use module_sdk_ledger::typed::{Code, Link, Ref, RegisterRecord, TypedRow};

use crate::domain::count::Tally;
use crate::domain::text::fmt_date;
use crate::hr::documents::average_check::OverpaymentDecision;
use crate::hr::documents::time_sheet::{
    T_ROWS, TimesheetCell, TimesheetHeader, TimesheetMode, TimesheetRow, TimesheetTables,
    TimesheetTotals,
};
use crate::hr::model::calendar::{Calendar, days};
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::catalogs::time_code::{self, ExtraHours, TIME_CODE, TimeBucket};
use crate::hr::model::catalogs::work_schedule::{DayPlan, Norm, Schedules};
use crate::hr::queries::employment::{Absences, Timeline};
use crate::hr::registers::hr_worked_time::WorkedTimeMove;
use crate::payroll::{ExtraKind, ExtraRow, posted_extra_rows};

/// The table part of the cells ([`TimesheetTables::F`]`.cells`).
pub const T_CELLS: &str = TimesheetTables::F.cells.name();
pub const FILL: &str = "hr.timeSheet.fill";
pub const MATRIX: &str = "hr.timeSheetGrid.get";

pub const MODES: &[(&str, &str)] = TimesheetMode::OPTIONS;

/// One cell of the timesheet.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    pub employee: Id,
    pub date: NaiveDate,
    /// Letter code of П-5.
    pub code: String,
    pub hours: Option<Hours>,
    pub manual: bool,
    /// The posted document the cell came from (vacation, sick leave, «Робота понад норму»).
    pub source: Option<Id>,
}

impl Cell {
    fn new(employee: Id, date: NaiveDate, code: &str, hours: Option<Decimal>) -> Self {
        Cell {
            employee,
            date,
            code: code.to_string(),
            hours: hours.map(Hours::new),
            manual: false,
            source: None,
        }
    }

    fn row(&self) -> Row {
        let f = TimesheetCell::F;
        let mut r = Row::new();
        r.write(f.employee, Ref::new(self.employee));
        r.write(f.date, self.date);
        r.write(f.code, Code::new(self.code.clone()));
        if let Some(h) = self.hours {
            r.write(f.hours, Hours::new(h.value().normalize()));
        }
        if self.manual {
            r.write(f.manual, true);
        }
        if let Some(s) = self.source {
            r.write(f.source, Link::new(s));
        }
        r
    }

    /// The generated row of the cell (by the schedule or from its document).
    pub(super) fn generated(&self) -> Generated {
        let rule = if self.source.is_some() {
            DOCUMENT_RULE
        } else {
            SCHEDULE_RULE
        };
        Generated::new(
            self.row(),
            RowKey::of([self.employee.to_string(), self.date.to_string()]),
            rule,
        )
    }

    pub(super) fn add_on(&self) -> bool {
        time_code::by_letter(&self.code).is_some_and(|c| c.add_on)
    }

    /// The hours of an absence that takes a part of a day worked («НЗ 4» next to «Р 4»): the day
    /// counts as worked, the absence by its hours. `worked` has the days with hours of work
    /// ([`days_worked`]): the hours of an absence on another day are of a whole day, and so are
    /// those of «ІН».
    pub(super) fn part_absence(&self, worked: &BTreeSet<(Id, NaiveDate)>) -> Option<Hours> {
        let absence = time_code::bucket_of(&self.code).is_none_or(|b| b == TimeBucket::Absence);
        self.hours.filter(|h| {
            absence
                && self.code != "ІН"
                && h.is_positive()
                && worked.contains(&(self.employee, self.date))
        })
    }
}

/// The days of each employee with hours of work (Р, РС, РВ).
fn days_worked<'a>(cells: impl IntoIterator<Item = &'a Cell>) -> BTreeSet<(Id, NaiveDate)> {
    cells
        .into_iter()
        .filter(|c| {
            matches!(
                time_code::bucket_of(&c.code),
                Some(TimeBucket::Worked | TimeBucket::Weekend)
            ) && c.hours.is_some_and(|h| h.is_positive())
        })
        .map(|c| (c.employee, c.date))
        .collect()
}

/// Whether the document is a v2 timesheet (has cells).
pub fn is_v2(doc: &Document) -> bool {
    !doc.rows(T_CELLS).is_empty()
}

/// Cells of the document as entered (rows without employee, date or code are skipped; a damaged
/// value is the error of its field).
pub fn read_cells(doc: &Document) -> Result<Vec<Cell>> {
    let f = TimesheetCell::F;
    let mut out = Vec::new();
    for r in doc.rows(T_CELLS) {
        let (Some(employee), Some(date)) = (r.read(f.employee)?, r.read(f.date)?) else {
            continue;
        };
        let code = code_of(r)?;
        if code.is_empty() {
            continue;
        }
        out.push(Cell {
            employee: employee.id(),
            date,
            code,
            hours: r.read(f.hours)?.map(Hours::value).map(Hours::new),
            manual: r.read_or_default(f.manual)?,
            source: source_of(r)?,
        });
    }
    Ok(out)
}

/// A cell's code, trimmed (empty if there is none).
pub(super) fn code_of(r: &Row) -> Result<String> {
    Ok(r.read(TimesheetCell::F.code)?
        .map(|c| c.code().trim().to_string())
        // saturate: a cell of hours without a code; the check of the document asks for one
        .unwrap_or_default())
}

/// A cell's source document (the field «Документ-джерело»); a malformed id is an error on the
/// field.
pub(super) fn source_of(r: &Row) -> Result<Option<Id>> {
    Ok(r.read(TimesheetCell::F.source)?.map(|l| l.id()))
}

/// Whether the timesheet records only the deviations. A blank mode means the full record; a damaged
/// value is an error on the field.
pub(super) fn deviations_only(doc: &Document) -> Result<bool> {
    Ok(doc.header.read(TimesheetHeader::F.mode)? == Some(TimesheetMode::Deviations))
}

/// The organization's employees employed for at least one day of month `p`, including civil-law
/// contractors: their absences produce no cells, but a timesheet may name them. Reads the cards by
/// a bounded page and the terms by the key of the register.
fn staff_of_month(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    p: Period,
) -> Result<Vec<Id>> {
    let mut out = Vec::new();
    for emp in Employee::list(ctx, org)? {
        let tl = Timeline::load(ctx, org, &emp)?;
        if !tl.clip(p.first_day(), p.last_day()).is_empty() {
            out.push(emp.id);
        }
    }
    Ok(out)
}

/// A scheduled day of an employee at their rate: the work code for the rate (Р, or РС for a
/// part-time rate; наказ № 489, П-5: код 02 — неповний робочий час) and the scheduled hours × rate.
/// The fill ([`Planner::day`]) and short-typed cells ([`complete_typed_cells`]) use the same rule.
struct RatedDay {
    code: &'static str,
    /// The scheduled hours of the day × the rate, to 0,01 hour; `None` for a day with no scheduled
    /// hours (a day off, a holiday), at any rate.
    hours: Option<Hours>,
    /// The day's night and evening hours, computed the same way.
    night: Option<Hours>,
    evening: Option<Hours>,
}

impl RatedDay {
    fn of(plan: DayPlan, rate: WorkRate) -> Self {
        // The schedule says whether the day has such hours; the rate only scales them.
        let at_rate = |x: Hours| {
            x.is_positive().then(|| {
                Hours::new(
                    (x.value() * rate.value())
                        .round_dp_with_strategy(2, module_sdk_ledger::kernel::ROUNDING),
                )
            })
        };
        RatedDay {
            code: if rate < WorkRate::new(Decimal::ONE) {
                "РС"
            } else {
                "Р"
            },
            hours: at_rate(plan.hours),
            night: at_rate(plan.night),
            evening: at_rate(plan.evening),
        }
    }
}

/// Plans the P-5 cells of a month from the schedules and posted documents (`hr.timeSheet.fill`).
/// Vacations, sick leaves, maternity leaves, business trips, payments at average earnings and
/// suspensions put their codes on every calendar day. Otherwise the day comes from the schedule: Р
/// (РС for a part-time rate) with hours × rate, plus РН / ВЧ of a shift. Hours from posted «Робота
/// понад норму» documents become НУ / РН / РВ with that document as the source.
pub struct Planner<'a> {
    ctx: &'a dyn module_sdk_ledger::BoundedReads,
    org: Id,
    cal: Calendar,
    schedules: Schedules,
    absences: Absences,
    absence_codes: HashMap<Id, &'static str>,
    extra: Vec<ExtraRow>,
}

impl<'a> Planner<'a> {
    /// Loads the plan for month `p`: the documents of the employees employed in it, found through
    /// the index of parties, so the read is bounded by the staff of the month.
    pub fn load(ctx: &'a dyn module_sdk_ledger::BoundedReads, org: &Id, p: Period) -> Result<Self> {
        let staff = staff_of_month(ctx, org, p)?;
        let absences = Absences::load_of(ctx, org, &staff, None)?;
        let mut absence_codes = HashMap::new();
        for a in &absences.list {
            if a.to >= p.first_day() && a.from <= p.last_day() {
                absence_codes.insert(a.doc, time_code::code_of_absence_doc(ctx, a)?);
            }
        }
        Ok(Planner {
            ctx,
            org: *org,
            cal: Calendar::load(ctx)?,
            schedules: Schedules::load_of(ctx, org, &staff)?,
            absences,
            absence_codes,
            extra: posted_extra_rows(ctx, org, &staff, p.first_day(), p.last_day(), None)?,
        })
    }

    pub fn cal(&self) -> &Calendar {
        &self.cal
    }

    pub fn schedules(&self) -> &Schedules {
        &self.schedules
    }

    /// The employees on the timesheet: employed for at least one day of the month and, if a
    /// division is given, in it on any day of the month. Civil-law contractors are not on the
    /// timesheet.
    pub fn employees(&self, p: Period, division: Option<Id>) -> Result<Vec<(Employee, Timeline)>> {
        let mut out = Vec::new();
        for emp in Employee::list(self.ctx, &self.org)? {
            if emp.employment.is_contractor() {
                continue;
            }
            let tl = Timeline::load(self.ctx, &self.org, &emp)?;
            let parts = tl.clip(p.first_day(), p.last_day());
            if parts.is_empty() {
                continue;
            }
            // Uses the division of the employment terms on the days of the month.
            if division.is_some()
                && !parts
                    .iter()
                    .any(|(from, _, _)| tl.dims_on(&emp, *from).into_value().division == division)
            {
                continue;
            }
            out.push((emp, tl));
        }
        Ok(out)
    }

    /// The norm of the employee's day: the scheduled hours × the rate of the terms; none on a day
    /// off and outside the employment.
    pub fn day_hours(&self, emp: &Employee, tl: &Timeline, d: NaiveDate) -> Option<Hours> {
        let terms = tl.terms_on(d).map(OnDate::into_value)?;
        RatedDay::of(self.schedules.day(&self.cal, emp, tl, d), terms.rate).hours
    }

    /// Planned cells of one employee and day.
    pub fn day(&self, emp: &Employee, tl: &Timeline, d: NaiveDate) -> Vec<Cell> {
        let Some(terms) = tl.terms_on(d).map(OnDate::into_value) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Some(a) = self.absences.of(&emp.id).find(|a| a.from <= d && d <= a.to) {
            // saturate: an absence without a code of its own is «інші причини» of the form П-5
            let code = self.absence_codes.get(&a.doc).copied().unwrap_or("І");
            let mut c = Cell::new(emp.id, d, code, None);
            c.source = Some(a.doc);
            out.push(c);
            return out;
        }
        let day = RatedDay::of(self.schedules.day(&self.cal, emp, tl, d), terms.rate);
        if let Some(hours) = day.hours {
            out.push(Cell::new(emp.id, d, day.code, Some(hours.value())));
            if let Some(night) = day.night {
                out.push(Cell::new(emp.id, d, "РН", Some(night.value())));
            }
            if let Some(evening) = day.evening {
                out.push(Cell::new(emp.id, d, "ВЧ", Some(evening.value())));
            }
        }
        for x in self
            .extra
            .iter()
            .filter(|x| x.employee == emp.id && x.date == d)
        {
            let code = match x.kind {
                Some(ExtraKind::Night) => "РН",
                Some(ExtraKind::Weekend) => "РВ",
                Some(ExtraKind::Overtime) | None => "НУ",
            };
            // The scheduled night hours of a shift stay as they are; the document pays its own
            // hours.
            if out.iter().any(|c| c.code == code) {
                continue;
            }
            let mut c = Cell::new(emp.id, d, code, Some(x.hours.value()));
            c.source = Some(x.doc);
            out.push(c);
        }
        out
    }

    /// The scheduled hours of an employee on a day at the rate of their terms, whatever the absence:
    /// those of a business trip. Zero on a day off and outside the employment.
    pub fn rated_hours(&self, emp: &Employee, tl: &Timeline, d: NaiveDate) -> Hours {
        let Some(terms) = tl.terms_on(d).map(OnDate::into_value) else {
            return Hours::ZERO;
        };
        match RatedDay::of(self.schedules.day(&self.cal, emp, tl, d), terms.rate).hours {
            Some(hours) => hours,
            None => Hours::ZERO,
        }
    }

    /// Planned cells of a month.
    pub fn month(&self, p: Period, emps: &[(Employee, Timeline)]) -> Vec<Cell> {
        let mut out = Vec::new();
        for (emp, tl) in emps {
            for d in days(p.first_day(), p.last_day()) {
                out.extend(self.day(emp, tl, d));
            }
        }
        out
    }

    /// An employee's monthly norm from the schedule and the rate.
    pub fn norm(&self, emp: &Employee, tl: &Timeline, p: Period) -> Norm {
        self.schedules
            .norm(&self.cal, emp, tl, p.first_day(), p.last_day())
    }

    /// Posted «Робота понад норму» rows of the month.
    pub fn extra_rows(&self) -> &[ExtraRow] {
        &self.extra
    }
}

/// The cells the timesheet stands for: the entered cells, plus, in `deviations` mode, the planned
/// cells for the other (employee, day) pairs of the document's employees.
pub fn effective_cells(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<Cell>> {
    let cells = read_cells(doc)?;
    if !deviations_only(doc)? {
        return Ok(cells);
    }
    let Some(p) = doc.header.read(TimesheetHeader::F.period)? else {
        return Ok(cells);
    };
    let planner = Planner::load(ctx, &doc.org, p)?;
    let entered: BTreeSet<(Id, NaiveDate)> = cells.iter().map(|c| (c.employee, c.date)).collect();
    let mut emps: Vec<Id> = cells.iter().map(|c| c.employee).collect();
    for r in doc.rows(T_ROWS) {
        if let Some(e) = r.read(TimesheetRow::F.employee)? {
            emps.push(e.id());
        }
    }
    emps.sort();
    emps.dedup();
    let mut out = cells;
    for id in emps {
        // No such card, so no cells (the document check names the row). Any other read failure is
        // an error of the recalculation, not a silent skip.
        let Some(emp) = Employee::load_opt(ctx, &id)? else {
            continue;
        };
        let tl = Timeline::load(ctx, &doc.org, &emp)?;
        for d in days(p.first_day(), p.last_day()) {
            if !entered.contains(&(id, d)) {
                out.extend(planner.day(&emp, &tl, d));
            }
        }
    }
    Ok(out)
}

/// Totals of one employee (table `rows`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Totals {
    pub worked_days: u32,
    pub worked_hours: Hours,
    pub evening: Hours,
    pub night: Hours,
    pub overtime: Hours,
    pub weekend: Hours,
    /// Days by absence code (vacations and other absences), in the order of П-5.
    pub absences: BTreeMap<String, u32>,
    /// Hours by the code of an absence that takes a part of a day ([`Cell::part_absence`]).
    pub part_absences: BTreeMap<String, Hours>,
    /// Hours of absence codes (ІН with hours, a part of a day).
    pub absence_hours: Hours,
}

impl Totals {
    pub fn absence_text(&self) -> String {
        let mut v: Vec<(&String, &u32)> = self.absences.iter().collect();
        v.sort_by_key(|(c, _)| {
            time_code::by_letter(c)
                .map(|d| d.digit.to_string())
                // saturate: a letter outside the classifier goes after its digital codes
                .unwrap_or_else(|| "99".into())
        });
        v.into_iter()
            .map(|(c, n)| format!("{c} {n}"))
            .chain(
                self.part_absences
                    .iter()
                    .map(|(c, h)| format!("{c} {} год", h.value().normalize())),
            )
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn absence_days(&self) -> u32 {
        self.absences.values().sum()
    }
}

/// Totals of one employee's cells (worked days are the dates with Р / РС / РВ).
pub fn totals(cells: &[&Cell]) -> Totals {
    let mut t = Totals::default();
    let mut worked: BTreeSet<NaiveDate> = BTreeSet::new();
    let mut absent: BTreeMap<String, BTreeSet<NaiveDate>> = BTreeMap::new();
    let with_hours = days_worked(cells.iter().copied());
    // The bucket of the code decides: ВД counts as a day of «Неявки».
    for c in cells {
        // saturate: a cell of an absence has no hours
        let h = c.hours.unwrap_or_default();
        match time_code::bucket_of(&c.code) {
            Some(TimeBucket::Worked) => {
                worked.insert(c.date);
                t.worked_hours += h;
            }
            Some(TimeBucket::Weekend) => {
                worked.insert(c.date);
                t.worked_hours += h;
                t.weekend += h;
            }
            Some(TimeBucket::Extra(ExtraHours::Evening)) => t.evening += h,
            Some(TimeBucket::Extra(ExtraHours::Night)) => t.night += h,
            Some(TimeBucket::Extra(ExtraHours::Overtime)) => t.overtime += h,
            // A custom code from the catalog counts with the other absences.
            Some(TimeBucket::Away | TimeBucket::Vacation | TimeBucket::Absence) | None => {
                t.absence_hours += h;
                match c.part_absence(&with_hours) {
                    Some(part) => *t.part_absences.entry(c.code.clone()).or_default() += part,
                    None => {
                        absent.entry(c.code.clone()).or_default().insert(c.date);
                    }
                }
            }
        }
    }
    t.worked_days = worked.iter().day_count();
    t.absences = absent
        .into_iter()
        .map(|(c, d)| (c, d.iter().day_count()))
        .collect();
    t
}

/// Writes an employee's totals into the «Працівники» fields ([`TimesheetRow`]). The document row
/// and the row totals of the matrix (`matrixInfo`) are both written here.
pub fn write_totals(r: &mut Row, t: &Totals) {
    let f = TimesheetRow::F;
    r.write(f.worked_days, WorkingDays::new(i64::from(t.worked_days)));
    r.write(f.worked_hours, hours_of(t.worked_hours.value()));
    r.write(f.evening_hours, hours_of(t.evening.value()));
    r.write(f.night_hours, hours_of(t.night.value()));
    r.write(f.overtime_hours, hours_of(t.overtime.value()));
    r.write(f.weekend_hours, hours_of(t.weekend.value()));
    r.write(f.absence_days, t.absence_text());
}

/// A day of the month according to the production calendar and the default schedule (a five-day,
/// 40-hour week): a column of the grid (`hr.timeSheetGrid.get`) and of the matrix (`matrixInfo`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DayInfo {
    pub working: bool,
    pub holiday: bool,
    /// The hours of the day under the default schedule.
    pub norm: Hours,
}

impl Planner<'_> {
    /// The day `d` of the grid ([`DayInfo`]).
    pub fn day_info(&self, d: NaiveDate) -> DayInfo {
        DayInfo {
            working: self.cal.is_working_day(d),
            holiday: self.cal.is_public_holiday(d),
            norm: hours_of(
                self.schedules
                    .default_schedule()
                    .day(&self.cal, d)
                    .hours
                    .value(),
            ),
        }
    }
}

/// The values of the cell matrix (`matrixInfo.cells`, [`super::model::TimesheetDayInfo`],
/// [`super::model::TimesheetEmployeeInfo`]): the timesheet's employees in its order
/// ([`super::staff::employees`]) with their personnel numbers and the totals of the effective cells
/// ([`totals`], as in the rows and `hr.timeSheetGrid.get`), and the days of the month with
/// [`Planner::day_info`]. `None` if there is no month.
pub fn matrix_info(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<module_sdk_ledger::meta::MatrixInfo>> {
    let Some(p) = doc.header.read(TimesheetHeader::F.period)? else {
        return Ok(None);
    };
    let planner = Planner::load(ctx, &doc.org, p)?;
    let cells = effective_cells(ctx, doc)?;
    let mut row_info = Vec::new();
    for id in super::staff::employees(doc)? {
        // No such card, so no row, as in the grid (the document check names it).
        let Some(emp) = Employee::load_opt(ctx, &id)? else {
            continue;
        };
        let mine: Vec<&Cell> = cells.iter().filter(|c| c.employee == id).collect();
        let mut r = Row::new();
        r.write(TimesheetCell::F.employee, Ref::new(id));
        // Writes the employee's presentation, like `employee$` in the rows of the document.
        r.insert(
            format!("{}$", TimesheetCell::F.employee.name()),
            emp.name.clone().into(),
        );
        r.write(super::model::TimesheetEmployeeInfo::F.tab_number, emp.code);
        write_totals(&mut r, &totals(&mine));
        row_info.push(r);
    }
    let f = super::model::TimesheetDayInfo::F;
    let col_info = days(p.first_day(), p.last_day())
        .map(|d| {
            let day = planner.day_info(d);
            let mut r = Row::new();
            r.write(f.date, d);
            r.write(f.norm_hours, day.norm);
            r.write(f.working, day.working);
            r.write(f.holiday, day.holiday);
            r
        })
        .collect();
    Ok(Some(module_sdk_ledger::meta::MatrixInfo {
        row_info,
        col_info,
    }))
}

/// The hours written to a row: to 0,01 hour, without trailing zeros.
pub fn hours_of(d: Decimal) -> Hours {
    Hours::new(
        d.round_dp_with_strategy(2, module_sdk_ledger::kernel::ROUNDING)
            .normalize(),
    )
}

/// The cells that «Заповнити» fills and the core merges. A cell is keyed by employee and day, so a
/// mark the accountant typed for a day replaces every mark the fill gives that day. The field
/// «Змінено вручну» is the origin of a cell (`FilledTable::flagged`): the core sets it on a
/// generated cell the accountant changed (a mark typed in the form or the grid), and the next fill
/// replaces any cell without it.
pub const CELLS_FILLED: FilledTable = FilledTable::new(T_CELLS, cell_key)
    .grouped(cell_employee)
    .flagged(TimesheetCell::F.manual.name());

/// The rows of «Працівники», derived from the cells by the recalculation. A row the recalculation
/// did not make (the accountant chose its employee with Ins, «Підбір», F9 in the grid, or by
/// putting another employee in a row) is «Додано вручну».
pub const ROWS_FILLED: FilledTable = FilledTable::new(T_ROWS, row_key);

fn cell_key(_doc: &Document, r: &Row) -> Result<Option<RowKey>> {
    let f = TimesheetCell::F;
    Ok(match (r.read(f.employee)?, r.read(f.date)?) {
        (Some(e), Some(d)) => Some(RowKey::of([e.id().to_string(), d.to_string()])),
        _ => None,
    })
}

fn cell_employee(r: &Row) -> Result<Option<String>> {
    Ok(r.read(TimesheetCell::F.employee)?
        .map(|e| e.id().to_string()))
}

fn row_key(_doc: &Document, r: &Row) -> Result<Option<RowKey>> {
    Ok(r.read(TimesheetRow::F.employee)?
        .map(|e| RowKey::of([e.id().to_string()])))
}

/// The rules for cells from the schedule, cells from a document and derived rows.
const SCHEDULE_RULE: &str = "hr.timesheet.schedule";
const DOCUMENT_RULE: &str = "hr.timesheet.document";
const ROW_RULE: &str = "hr.timesheet.row";

/// A derived row of «Працівники» of the employee `id` (not «Додано вручну»).
pub(super) fn derived_row(r: Row, id: Id) -> Row {
    fill::derived(r, RowKey::of([id]), ROW_RULE)
}

/// What the accountant entered in a row of «Працівники»: the recalculation and «Заповнити» keep
/// it.
#[derive(Debug, Clone)]
pub(super) struct EnteredRow {
    pub(super) employee: Id,
    /// The flag «Додано вручну» is set, or the row has no origin — the accountant chose its
    /// employee.
    pub(super) manual: bool,
    /// The reason of absences.
    note: Option<String>,
    /// The decision about the salary paid for idle days.
    idle_overpayment: Option<OverpaymentDecision>,
    /// The order that keeps the full pay for them.
    idle_overpayment_order: Option<String>,
}

impl EnteredRow {
    /// The row of an employee the accountant entered nothing in.
    pub(super) fn of(employee: Id) -> Self {
        EnteredRow {
            employee,
            manual: false,
            note: None,
            idle_overpayment: None,
            idle_overpayment_order: None,
        }
    }

    /// A fresh row of the employee with what the accountant entered.
    pub(super) fn to_row(&self) -> Row {
        let f = TimesheetRow::F;
        let mut r = Row::new();
        r.write(f.employee, Ref::new(self.employee));
        if self.manual {
            r.write(f.manual, true);
        }
        r.write_opt(f.note, self.note.clone().filter(|n| !n.is_empty()));
        r.write_opt(f.idle_overpayment, self.idle_overpayment);
        r.write_opt(
            f.idle_overpayment_order,
            self.idle_overpayment_order
                .clone()
                .filter(|o| !o.is_empty()),
        );
        r
    }
}

/// The rows of «Працівники» of the document ([`EnteredRow`]); a row without an employee is none (a
/// malformed value is the error of its field).
pub(super) fn read_rows(doc: &Document) -> Result<Vec<EnteredRow>> {
    let f = TimesheetRow::F;
    let mut out = Vec::new();
    for r in doc.rows(T_ROWS) {
        let Some(employee) = r.read(f.employee)? else {
            continue;
        };
        out.push(EnteredRow {
            employee: employee.id(),
            manual: r.read(f.manual)? == Some(true) || ROWS_FILLED.is_entered(r)?,
            note: r.read(f.note)?,
            idle_overpayment: r.read(f.idle_overpayment)?,
            idle_overpayment_order: r.read(f.idle_overpayment_order)?,
        });
    }
    Ok(out)
}

/// The employees that the cells of a timesheet name, each read once with the terms of employment.
pub(super) struct StaffCache<'a> {
    ctx: &'a dyn module_sdk_ledger::BoundedReads,
    org: Id,
    read: HashMap<Id, Option<(Employee, Timeline)>>,
}

impl<'a> StaffCache<'a> {
    pub(super) fn new(ctx: &'a dyn module_sdk_ledger::BoundedReads, org: Id) -> Self {
        StaffCache {
            ctx,
            org,
            read: HashMap::new(),
        }
    }

    /// The employee `id`, `None` if there is no such card. A card or terms that do not read are an
    /// error, never a missing employee.
    pub(super) fn of(&mut self, id: &Id) -> Result<Option<&(Employee, Timeline)>> {
        let found = match self.read.entry(*id) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(new) => new.insert(match Employee::load_opt(self.ctx, id)? {
                Some(emp) => {
                    let tl = Timeline::load(self.ctx, &self.org, &emp)?;
                    Some((emp, tl))
                }
                None => None,
            }),
        };
        Ok(found.as_ref())
    }
}

/// How messages name a cell, the same as in every timesheet check: «"Лисенко Андрій Петрович"
/// 02.03.2022», or just the day if the employee has no card.
pub(super) fn cell_label(employee: Option<&str>, date: NaiveDate) -> String {
    match employee {
        Some(name) => format!("«{name}» {}", fmt_date(date)),
        None => fmt_date(date),
    }
}

/// Returns a cell's code as the form or the catalog «Види робочого часу» spells it: `code` itself
/// or in capitals («тн» → «ТН», «др» → «ДР»). `None` if neither has it. Looks the code up instead
/// of listing the catalog, because the recalculation gets only bounded reads.
fn known_code(ctx: &dyn module_sdk_ledger::BoundedReads, code: &str) -> Result<Option<String>> {
    let catalog = ctx.app().catalog_meta(TIME_CODE).is_some();
    for c in [code.to_string(), code.to_uppercase()] {
        if time_code::by_letter(&c).is_some()
            || (catalog && ctx.catalog_by_code(TIME_CODE, &c)?.is_some())
        {
            return Ok(Some(c));
        }
    }
    Ok(None)
}

/// The error for a code that is in neither П-5 nor the catalog.
pub(super) fn unknown_code(label: &str, code: &str) -> String {
    format!("{label}: невідомий код «{code}» — оберіть вид часу з довідника «Види робочого часу»")
}

/// Completes cells typed in short form in the timesheet grid (the grid sends what was typed; the
/// rules are the server's):
/// - hours without a code get the work code of the rate on that day ([`RatedDay`]): «8» becomes «Р
///   8», or «РС 8» for a part-time rate;
/// - a work code for a day (Р, РС, РВ) without hours gets the hours of that day in the employee's
///   schedule × their rate («Р» on an 8-hour day at 0,5 rate is «Р 4»); on a day with no scheduled
///   hours (a day off, a holiday, the employee not employed) the code stays without hours, and the
///   timesheet check asks for them;
/// - a code typed in lower case («тн», «др») becomes the code of the form or of the catalog «Види
///   робочого часу» («ТН», «ДР»);
/// - a code found in neither is an error on the cell as it is typed, not at posting;
/// - a cell for an employee and a day with neither a code nor hours is an error on the cell, unless
///   it is «Змінено вручну»: a day the accountant cleared (Delete in the grid), which «Заповнити»
///   leaves empty.
fn complete_typed_cells(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
    planner: &Planner<'_>,
) -> Result<()> {
    let f = TimesheetCell::F;
    let org = doc.org;
    let Some(rows) = doc.tables.get_mut(T_CELLS) else {
        return Ok(());
    };
    let mut staff = StaffCache::new(ctx, org);
    let mut errors = Vec::new();
    for (i, r) in rows.iter_mut().enumerate() {
        let (Some(employee), Some(date)) = (r.read(f.employee)?, r.read(f.date)?) else {
            continue;
        };
        let employee = employee.id();
        let entry = staff.of(&employee)?;
        let rated = entry.and_then(|(emp, tl)| {
            let rate = tl.terms_on(date).map(OnDate::into_value)?.rate;
            Some(RatedDay::of(
                planner.schedules().day(planner.cal(), emp, tl, date),
                rate,
            ))
        });
        // The document check names an unknown employee; the message about the cell gives the day.
        let label = cell_label(entry.map(|(e, _)| e.name.as_str()), date);
        let mut code = code_of(r)?;
        if !code.is_empty() {
            match known_code(ctx, &code)? {
                // A code typed in small letters is the code of П-5 or of the catalog.
                Some(c) if c != code => {
                    code = c;
                    r.write(f.code, Code::new(code.clone()));
                }
                Some(_) => {}
                // A code found in neither is rejected as it is typed, not at posting.
                None => {
                    errors.push(FieldError::new(
                        format!("{T_CELLS}[{i}].{}", f.code.name()),
                        unknown_code(&label, &code),
                    ));
                    continue;
                }
            }
        }
        let hours = r.read(f.hours)?.map(Hours::value);
        match (code.is_empty(), hours) {
            // A day cleared by hand (Delete in the grid) is «Змінено вручну» without a mark. The
            // fill leaves it empty (`CELLS_FILLED` keeps an entered cell), and nothing is counted.
            (true, None) if r.read(f.manual)? == Some(true) => {}
            (true, None) => {
                errors.push(FieldError::new(
                    format!("{T_CELLS}[{i}].{}", f.code.name()),
                    format!("{label}: вкажіть код виду часу або години"),
                ));
            }
            (true, Some(_)) => match (&rated, entry) {
                (Some(day), _) => r.write(f.code, Code::new(day.code.to_string())),
                // No rate on the day: the hours have no code, the cell would be lost.
                (None, Some(_)) => errors.push(FieldError::new(
                    format!("{T_CELLS}[{i}].{}", f.employee.name()),
                    format!("{label}: працівник не працює в організації в цей день"),
                )),
                (None, None) => errors.push(FieldError::new(
                    format!("{T_CELLS}[{i}].{}", f.employee.name()),
                    format!("{label}: працівника не знайдено в організації"),
                )),
            },
            (false, None) => {
                let work = matches!(
                    time_code::bucket_of(&code),
                    Some(TimeBucket::Worked | TimeBucket::Weekend)
                );
                if let Some(h) = rated.as_ref().and_then(|d| d.hours).filter(|_| work) {
                    r.write(f.hours, hours_of(h.value()));
                }
            }
            (false, Some(_)) => {}
        }
    }
    Error::check(errors)
}

/// Recalculation of a v2 timesheet: `rows` from the cells, the norm of the month.
pub fn recalc(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &mut Document) -> Result<()> {
    let h = TimesheetHeader::F;
    let Some(p) = doc.header.read(h.period)? else {
        return Ok(());
    };
    let planner = Planner::load(ctx, &doc.org, p)?;
    complete_typed_cells(ctx, doc, &planner)?;
    let five = planner.schedules().default_schedule().norm(
        planner.cal(),
        p.first_day(),
        p.last_day(),
        Decimal::ONE,
    );
    doc.header
        .write(h.norm_days, WorkingDays::new(i64::from(five.days)));
    doc.header.write(h.norm_hours, hours_of(five.hours.value()));
    let cells = effective_cells(ctx, doc)?;
    let f = TimesheetRow::F;

    // The employees of the timesheet: the rows of the document — the ones with cells and the ones
    // added by hand without cells yet — then the employees that have only cells; a row keeps what
    // the accountant entered in it ([`EnteredRow`]).
    let mut order: Vec<EnteredRow> = Vec::new();
    for row in read_rows(doc)? {
        let has_cells = cells.iter().any(|c| c.employee == row.employee);
        if (row.manual || has_cells) && !order.iter().any(|e| e.employee == row.employee) {
            order.push(row);
        }
    }
    for c in &cells {
        if !order.iter().any(|e| e.employee == c.employee) {
            order.push(EnteredRow::of(c.employee));
        }
    }
    let mut rows = Vec::new();
    let mut total_days = WorkingDays::ZERO;
    for entered in order {
        let (id, manual) = (entered.employee, entered.manual);
        let mine: Vec<&Cell> = cells.iter().filter(|c| c.employee == id).collect();
        let t = totals(&mine);
        let worked = WorkingDays::new(i64::from(t.worked_days));
        let mut r = entered.to_row();
        write_totals(&mut r, &t);
        if let Some(emp) = Employee::load_opt(ctx, &id)? {
            let tl = Timeline::load(ctx, &doc.org, &emp)?;
            let n = planner.norm(&emp, &tl, p);
            r.write(f.norm_days, WorkingDays::new(i64::from(n.days)));
            r.write(f.norm_hours, hours_of(n.hours.value()));
        }
        total_days += worked;
        // The row of an employee added by hand has no origin; the others are derived.
        rows.push(if manual { r } else { derived_row(r, id) });
    }
    doc.tables.insert(T_ROWS.into(), rows);
    doc.totals.write(TimesheetTotals::F.total, total_days);
    Ok(())
}

/// Movements of a posted v2 timesheet: `hr.worked_time` per cell on its day.
pub fn post(ctx: &dyn PostingReads, doc: &Document, set: &mut MovementSet) -> Result<()> {
    let cells = effective_cells(ctx, doc)?;
    let with_hours = days_worked(&cells);
    for c in &cells {
        // saturate: a cell of an absence has no hours
        let hours = c.hours.unwrap_or_default();
        set.movement(
            WorkedTimeMove {
                employee: Ref::new(c.employee),
                code: c.code.clone(),
                days: if c.add_on() || c.part_absence(&with_hours).is_some() {
                    0
                } else {
                    1
                },
                hours: Qty::new(hours.value()),
            }
            .receipt()
            .at(Moment::new(c.date, doc.seq)),
        );
    }
    Ok(())
}

/// Per (employee, month) data of the posted v2 timesheets for the payroll.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SheetHours {
    /// Hours of Р / РС / РВ by date.
    pub worked_by_date: BTreeMap<NaiveDate, Decimal>,
    /// Night, overtime and day-off hours not covered by «Робота понад норму» (no source):
    /// `(date, code, hours)`.
    pub extras: Vec<(NaiveDate, String, Decimal)>,
    /// The days marked «НЗ» (an absence for a reason not known yet), whole or in part.
    pub unexplained: Vec<NaiveDate>,
    /// The evening hours («ВЧ»), a part of the hours worked on the day: `(date, hours)`.
    pub evening: Vec<(NaiveDate, Hours)>,
    /// Number of the timesheet.
    pub number: String,
    pub doc: Option<Id>,
}

/// Hours from the posted v2 timesheets of months `from..=to`, by (employee, month). Finds these
/// timesheets through the index of accounting months, so the read is bounded by organization ×
/// months.
pub fn posted_hours_of_months(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    from: Period,
    to: Period,
) -> Result<HashMap<(Id, Period), SheetHours>> {
    let docs = crate::queries::page::posted_of_months(
        ctx,
        org,
        &[crate::hr::documents::time_sheet::TIMESHEET_DOC],
        from,
        to,
    )?;
    sheet_hours_of(ctx, &docs)
}

/// Hours from the v2 timesheets among `docs` (in book order).
fn sheet_hours_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    docs: &[Document],
) -> Result<HashMap<(Id, Period), SheetHours>> {
    let mut out: HashMap<(Id, Period), SheetHours> = HashMap::new();
    for d in docs.iter().filter(|d| is_v2(d)) {
        let Some(p) = d.header.read(TimesheetHeader::F.period)? else {
            continue;
        };
        for c in effective_cells(ctx, d)? {
            let e = out.entry((c.employee, p)).or_default();
            e.number = d.number.clone();
            e.doc = Some(d.id);
            // saturate: a cell of an absence has no hours
            let h = c.hours.unwrap_or_default();
            match c.code.as_str() {
                "Р" | "РС" => *e.worked_by_date.entry(c.date).or_default() += h.value(),
                "РВ" => {
                    *e.worked_by_date.entry(c.date).or_default() += h.value();
                    if c.source.is_none() {
                        e.extras.push((c.date, c.code.clone(), h.value()));
                    }
                }
                "ВЧ" if h.is_positive() => e.evening.push((c.date, h)),
                "НЗ" => e.unexplained.push(c.date),
                "РН" | "НУ" if c.source.is_none() => {
                    e.extras.push((c.date, c.code.clone(), h.value()))
                }
                _ => {}
            }
        }
    }
    Ok(out)
}
