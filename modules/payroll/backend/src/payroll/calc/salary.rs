//! Step 1 of the month: the salary for worked days or hours (the month's working days by the
//! production calendar or the work schedule minus the absences), split at changes of the employment
//! terms, and the amount due for a month under the current personnel data.
//!
//! With recording on (the explanation of the filled values of a payroll,
//! [`crate::payroll::explain::salary`]), the same arithmetic gives the traces of the values the
//! fill sets in a salary row (the worked days and the norm, `payroll.worked_days`; the salary,
//! `payroll.salary_by_days`) and of the month's salary (the recalculation of past months).

mod by_schedule;
mod short_days;
pub(crate) mod typed_amount;

use by_schedule::{SalaryMonth, salary_by_schedule};
use short_days::ShortDays;
pub(crate) use short_days::{Worked, time_t};

use crate::hr::WorkRate;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kernel::Hours;
use module_sdk_ledger::norms::keys;
use std::collections::BTreeSet;

use chrono::NaiveDate;
use module_sdk_ledger::kernel::trace::{Calc, DocRef, Reason, Source, Trace, Unit, Val, Value};
use module_sdk_ledger::prelude::*;
use rust_decimal_macros::dec;

use crate::domain::count::Tally;
use crate::domain::text::fmt_amount;
use crate::hr::Employee;
use crate::hr::SalaryWeek;
use crate::hr::{PayBasis, Terms, Timeline, days as each_day};
use crate::payroll::calc::{AccrualRow, Env, PayrollDocs, T_ACCRUALS};
use crate::payroll::documents::payroll_accrual::model::AccrualLine;
use crate::payroll::domain::rules;
use crate::payroll::domain::rules::pay_reasons as why;
use crate::payroll::explain::salary as rule;
use crate::payroll::model::catalogs::accrual_kind::{AccrualKind, Method, kind_codes};
use crate::payroll::model::rates;
use crate::payroll::registers::payroll_accruals::AccrualFact;
use module_sdk_ledger::typed::{Ref, TypedRow};

/// A builder that records when `on`.
pub(crate) fn calc_of(on: bool) -> Calc {
    if on { Calc::on() } else { Calc::off() }
}

/// The hourly rate of a salaried employee: `salary / norm hours` (ст. 106, 108 КЗпП), unrounded.
/// A span without norm hours — a shift roster of the norm «Сума годин графіка» not posted yet — has
/// no rate: the payroll names the employee and the span instead of taking the salary for the rate
/// of an hour.
pub(crate) fn hourly_of_salary_t(
    c: &mut Calc,
    salary: &Val,
    norm: &Val,
    employee: &str,
    span: &str,
) -> Result<Val> {
    rules::hourly_rate_t(c, salary, norm).ok_or_else(|| {
        Error::business(format!(
            "{employee}: за графіком роботи норма годин за {span} — 0, тому годинної ставки з окладу немає. Проведіть «Графік змінності» за цей період або перевірте графік роботи працівника."
        ))
    })
}

/// Another document as the source of an operand (`Source::Input` when it cannot be read: the
/// source only names where the number came from).
pub(crate) fn doc_source(ctx: &dyn module_sdk_ledger::BoundedReads, id: &Id) -> Source {
    match ctx.document(id) {
        Ok(d) => {
            Source::document(DocRef::new(d.id, d.doc_type, d.number, d.date).version(d.version))
        }
        Err(_) => Source::Input,
    }
}

/// The source of a legal norm on a date (`Source::Input` if it is not set: the calculation reads
/// the number itself and reports its own errors).
pub(crate) fn norm_source<T>(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    key: module_sdk_ledger::norms::Norm<T>,
    date: NaiveDate,
) -> Source {
    crate::payroll::model::norms::source(ctx, key, date)
}

/// The source of an option of the payroll accounting policy in force on `date`: the policy record
/// that sets it, or the default value (`validFrom` empty).
pub(crate) fn policy_source(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    date: NaiveDate,
    option: &str,
) -> Source {
    let section = crate::model::policy::POLICY_KEY;
    // The edition that set the option, not its value (the typed reader of the section reads the
    // value). An option that is not set is the default from its metadata, of no edition.
    let valid_from = ctx
        .policy_record(org, date)
        // saturate: the source of a trace (an explanation, not a value): what cannot be read names no source
        .ok()
        .and_then(|p| p.set_from::<crate::model::policy::PayrollPolicy>(option));
    Source::policy(section, option, valid_from)
}

/// Where the terms of a part of the month come from: the HR order that set them, or the card.
pub(crate) fn terms_source(
    env: &Env<'_>,
    emp: &Employee,
    order: Option<Id>,
    field: &str,
) -> Source {
    match order {
        Some(id) => doc_source(env.ctx, &id),
        None => Source::catalog(crate::hr::EMPLOYEE, emp.id, field),
    }
}

/// The traces of the values the fill sets in one accrual row: `(field, trace)`.
pub type RowTraces = Vec<(&'static str, Trace)>;

/// The salary of a month on the schedule in force on a day ([`month_salary`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MonthSalary {
    /// The salary the month is paid by.
    pub amount: Amount,
    /// The salary of the terms and the weekly hours (of the schedule, normal) it grew by; `None`
    /// when it is the salary of the terms.
    longer: Option<(Amount, Hours, Hours)>,
}

impl MonthSalary {
    /// The operand of the salary: `source` is that of the terms.
    pub fn operand(self, c: &mut Calc, source: impl FnOnce() -> Source) -> Val {
        let v = c.amount("salary", self.amount, source);
        match self.longer {
            None => v,
            Some((salary, weekly, normal)) => c.because(v, || {
                Reason::new(why::LONGER_WEEK)
                    .param("salary", Value::money(salary))
                    .param("weekly", Value::hours(weekly.value()))
                    .param("normal", Value::hours(normal.value()))
            }),
        }
    }

    /// The salary in the note of a row.
    pub fn text(self) -> String {
        match self.longer {
            None => fmt_amount(self.amount),
            Some((salary, weekly, normal)) => format!(
                "{} × {} / {} год (оклад за {} год, ч. 7 ст. 6 Закону № 2136-IX)",
                fmt_amount(salary),
                weekly.value().normalize(),
                normal.value().normalize(),
                normal.value().normalize()
            ),
        }
    }
}

/// A schedule in force on a day whose week is longer than the normal one, for workers at critical
/// infrastructure objects.
struct LongerWeek {
    weekly: Hours,
    normal: Hours,
    /// The salary grows in proportion.
    raises: bool,
    /// The schedule says what week the salary is set for, or the month is fixed.
    stated: bool,
}

impl LongerWeek {
    /// «оплата праці здійснюється у розмірі, збільшеному пропорційно до збільшення норми праці»
    /// (ч. 7 ст. 6 Закону № 2136-IX), while martial law is in force. That part and the scope of
    /// critical infrastructure came with the same Закон № 2352-IX, so the dated norm of the scope
    /// says since when.
    fn on(env: &Env<'_>, emp: &Employee, tl: &Timeline, d: NaiveDate) -> Result<Option<Self>> {
        let sch = env.schedules(&emp.id)?;
        let s = sch.of(emp, tl, d);
        if !s.critical_infrastructure || !env.cal.is_martial(d) {
            return Ok(None);
        }
        let normal = sch.week_normal(d)?;
        if s.weekly_hours <= normal || !crate::hr::critical_infrastructure_week(env.ctx, d)? {
            return Ok(None);
        }

        let history = env.longer_week_history()?;
        let fixed = |last: Option<NaiveDate>| last.is_some_and(|last| d <= last);
        // What the program did before the schedule could say it: one release raised the salary
        // of a schedule without its mark, an earlier one paid the salary of the card.
        let former = !fixed(history.plain_through)
            && match s.salary_covers_week {
                Some(covers) => !covers,
                None => history.raised_unmarked,
            };
        // The recalculation changes nothing in a month closed before the statement was asked for.
        let (raises, stated) = if fixed(history.plain_through) || fixed(history.former_through) {
            (former, true)
        } else {
            match s.salary_week {
                Some(week) => (week == SalaryWeek::Normal, true),
                None => (former, false),
            }
        };
        Ok(Some(LongerWeek {
            weekly: s.weekly_hours,
            normal,
            raises,
            stated,
        }))
    }
}

/// How the salary of a longer week is paid while its schedule does not say what week the salary is
/// set for: `Some(true)` — raised as before, `Some(false)` — as set. `None`: there is nothing to
/// state.
pub(crate) fn longer_week_not_stated(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    d: NaiveDate,
) -> Result<Option<bool>> {
    let terms = crate::print::common::terms_on(tl, emp, d);
    if tl.dims_on(emp, d).into_value().pay_basis.is_hourly() || !terms.salary.is_positive() {
        return Ok(None);
    }
    Ok(LongerWeek::on(env, emp, tl, d)?
        .filter(|week| !week.stated)
        .map(|week| week.raises))
}

/// The texts of the warnings about the `employees` whose salary on `d` is of a longer week with no
/// statement of the week it is set for ([`longer_week_not_stated`]).
pub(crate) fn salary_weeks_not_stated(
    env: &Env<'_>,
    employees: &BTreeSet<Id>,
    d: NaiveDate,
) -> Result<Vec<String>> {
    let (mut raised, mut plain) = (BTreeSet::new(), BTreeSet::new());
    for employee in employees {
        let emp = Employee::load(env.ctx, employee)?;
        let tl = Timeline::load(env.ctx, &env.org, &emp)?;
        match longer_week_not_stated(env, &emp, &tl, d)? {
            Some(true) => raised.insert(emp.name),
            Some(false) => plain.insert(emp.name),
            None => false,
        };
    }

    let names = |set: BTreeSet<String>| set.into_iter().collect::<Vec<_>>().join(", ");
    let mut out = Vec::new();
    if !raised.is_empty() {
        out.push(format!(
            "{}: оклад збільшено пропорційно тижню понад 40 годин, як і раніше (ч. 7 ст. 6 Закону № 2136-IX). Підтвердьте, що оклад установлено за 40 годин: виберіть у графіку «Оклад установлено за» — «Звичайний тиждень». Якщо оклад уже за весь тиждень графіка, виберіть це й розрахуйте зарплату ще раз",
            names(raised)
        ));
    }
    if !plain.is_empty() {
        out.push(format!(
            "{}: тиждень графіка довший за 40 годин, а за яку тривалість тижня встановлено оклад — не вказано. Оклад нараховано без збільшення. Виберіть у графіку «Оклад установлено за» і розрахуйте зарплату ще раз: оклад за 40 годин збільшується пропорційно нормі (ч. 7 ст. 6 Закону № 2136-IX)",
            names(plain)
        ));
    }
    Ok(out)
}

/// The salary of the terms, `salary`, for a month on the schedule in force on `d`: a salary set for
/// the normal week is `salary × weekly / normal` on a longer one ([`LongerWeek`]). A tariff per
/// hour already pays the longer week by its hours.
pub(crate) fn month_salary(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    d: NaiveDate,
    salary: Amount,
) -> Result<MonthSalary> {
    let Some(week) = LongerWeek::on(env, emp, tl, d)?.filter(|week| week.raises) else {
        return Ok(MonthSalary {
            amount: salary,
            longer: None,
        });
    };
    Ok(MonthSalary {
        amount: Amount::new(salary.decimal() * week.weekly.value() / week.normal.value()),
        longer: Some((salary, week.weekly, week.normal)),
    })
}

/// What the trace of a salary part keeps for the minimum wage top-up of its month ([`month_due`]):
/// the operands of the working time share and of the hours.
#[derive(Debug, Clone)]
pub(crate) struct PartTrace {
    pub rate: WorkRate,
    /// The HR order of the terms (`None` if they come from the card).
    pub order: Option<Id>,
    pub worked: Worked,
    /// The trace of the worked days (`payroll.worked_days`; with the recording on).
    pub days: Option<Trace>,
    /// The norm for the working time share (at least 1 day on a schedule).
    pub share_norm: u32,
    /// Hours of an hourly row and their trace.
    pub hours: Option<(Decimal, Option<Trace>)>,
}

/// A part of a month without a salary: the days worked, the rate and, with recording on, their
/// traces (`days`, `normDays`, `workRate`).
#[derive(Debug, Clone)]
pub(crate) struct UnpaidPart {
    pub days: u32,
    pub rate: WorkRate,
    pub traces: RowTraces,
}

/// Salary of a month (or of a part of it) for an employee.
#[derive(Debug, Clone, Default)]
pub(crate) struct SalaryCalc {
    pub rows: Vec<AccrualRow>,
    pub total: Amount,
    pub share: Exact,
    pub worked: u32,
    pub norm: u32,
    pub last_salary: Amount,
    /// The days worked and the rate of the parts of the month without a salary (a piece worker):
    /// the time his minimum wage is guaranteed for
    /// ([`crate::payroll::documents::piece_work::carry_time`]).
    pub unpaid: Vec<UnpaidPart>,
    /// With recording on, the traces of the filled values of each row (`days`, `normDays`, `base`,
    /// `hours`), in the order of `rows`.
    pub traces: Vec<RowTraces>,
    /// The parts of `rows` for the top-up of the month ([`month_due`]): the share of the working
    /// time and the hours (their traces with the recording on).
    pub parts: Vec<PartTrace>,
    /// With the recording on: the trace of `total` (`payroll.salary_by_days`).
    pub total_trace: Option<Trace>,
}

impl SalaryCalc {
    /// The share of the full working time in the parts of the month without a salary (`unpaid`) and
    /// their average rate: the time [`crate::payroll::documents::piece_work::carry_time`] puts on
    /// the piece-rate row, as the indexation reads it. `None` without a day worked.
    pub(crate) fn unpaid_time(&self) -> Option<(Exact, Exact)> {
        let days: Exact = self.unpaid.iter().map(|u| Exact::new(u.days.into())).sum();
        let at_rate: Exact = self
            .unpaid
            .iter()
            .map(|u| Exact::new(u.days.into()) * Exact::new(u.rate.value()))
            .sum();
        let share = at_rate.checked_div(Exact::new(self.norm.into()))?;
        Some((share, at_rate.checked_div(days)?))
    }
}

pub(crate) fn salary_calc(
    env: &Env<'_>,
    salary_kind: Id,
    emp: &Employee,
    tl: &Timeline,
    p: Period,
) -> Result<SalaryCalc> {
    salary_calc_t(env, salary_kind, emp, tl, p, false)
}

/// [`salary_calc`] with the traces when `on`.
pub(crate) fn salary_calc_t(
    env: &Env<'_>,
    salary_kind: Id,
    emp: &Employee,
    tl: &Timeline,
    p: Period,
    on: bool,
) -> Result<SalaryCalc> {
    salary_in_range(
        env,
        salary_kind,
        emp,
        tl,
        p,
        (p.first_day(), p.last_day()),
        super::late_idle::salary_days(env, emp, tl, p)?,
        on,
    )
}

/// An employee's posted timesheet for month `p` as a source (the last one that names the employee),
/// else `Source::Input`. A damaged employee value in a timesheet row or cell is an error that names
/// its field, not a source «as entered».
fn timesheet_source(env: &Env<'_>, emp: &Id, p: Period) -> Result<Source> {
    if let Some(id) = env.sheet_hours(emp, p)?.and_then(|s| s.doc) {
        return Ok(doc_source(env.ctx, &id));
    }
    let doc = crate::hr::TIMESHEET_DOC;
    if env.ctx.app().document_meta(doc).is_none() {
        return Ok(Source::Input);
    }
    // Reads the month's timesheets by the index of accounting months.
    let docs = crate::queries::page::posted_of_months(env.ctx, &env.org, &[doc], p, p)?;
    for d in docs.iter().rev() {
        if timesheet_names(d, emp)? {
            return Ok(Source::document(
                DocRef::new(d.id, d.doc_type.clone(), d.number.clone(), d.date).version(d.version),
            ));
        }
    }
    Ok(Source::Input)
}

/// Whether a timesheet names the employee: a cell of v2 or a row of the employees.
fn timesheet_names(d: &Document, emp: &Id) -> Result<bool> {
    use crate::hr::{T_TIMESHEET_CELLS, T_TIMESHEET_ROWS, TimesheetCell, TimesheetRow};
    for c in d.rows(T_TIMESHEET_CELLS) {
        if c.read(TimesheetCell::F.employee)?.map(|e| e.id()) == Some(*emp) {
            return Ok(true);
        }
    }
    for r in d.rows(T_TIMESHEET_ROWS) {
        if r.read(TimesheetRow::F.employee)?.map(|e| e.id()) == Some(*emp) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The worked days of the parts of a month while they are computed: `days − absences` by part, then
/// the days the timesheet did not count are taken off the parts from the end of the month.
struct DaysOfParts {
    calcs: Vec<Calc>,
    worked: Vec<Val>,
}

/// How the timesheet of the month was used for the salary days ([`DaysOfParts::cut`]). The note of
/// the salary row says so (a row that paid calendar days is not marked «(за табелем)»).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SheetDays {
    /// No timesheet of the month.
    None,
    /// The days of the timesheet: as many as the calendar (the schedule) or fewer.
    Used,
    /// The timesheet has more worked days than the calendar (the schedule): the salary pays the
    /// days of the norm.
    Above {
        timesheet: u32,
        calendar: u32,
        summarized: bool,
    },
}

impl SheetDays {
    /// The end of the note of a salary row.
    fn note(self) -> String {
        match self {
            SheetDays::None => String::new(),
            SheetDays::Used => " (за табелем)".to_string(),
            SheetDays::Above {
                timesheet,
                calendar,
                summarized: true,
            } => format!(
                " (за табелем {timesheet} дн., за нормою {calendar} — години понад норму оплачуються наприкінці облікового періоду як надурочні, ст. 106 КЗпП)"
            ),
            SheetDays::Above {
                timesheet,
                calendar,
                summarized: false,
            } => format!(
                " (за табелем {timesheet} дн., за нормою {calendar} — дні понад норму окладом не оплачуються; робота у вихідний день — окремим рядком, ст. 72 КЗпП)"
            ),
        }
    }
}

impl DaysOfParts {
    /// Applies the timesheet days (`target` worked days of the whole month): the excess over the
    /// target is taken off the parts from the end. More days in the timesheet than in the calendar
    /// change nothing, because the salary pays the norm; the trace of the last part says why
    /// ([`SheetDays::Above`]).
    fn cut(
        &mut self,
        env: &Env<'_>,
        emp: &Id,
        p: Period,
        target: Option<u32>,
        summarized: bool,
    ) -> Result<SheetDays> {
        let Some(target) = target else {
            return Ok(SheetDays::None);
        };
        let available: u32 = self.worked.iter().map(day_count).sum();
        if target > available {
            if let Some(c) = self.calcs.last_mut() {
                let code = if summarized {
                    why::TIMESHEET_DAYS_ABOVE_SUMMARIZED
                } else {
                    why::TIMESHEET_DAYS_ABOVE
                };
                c.note(|| {
                    Reason::new(code)
                        .param("timesheet", Value::days(i64::from(target)))
                        .param("calendar", Value::days(i64::from(available)))
                });
            }
            return Ok(SheetDays::Above {
                timesheet: target,
                calendar: available,
                summarized,
            });
        }
        let mut excess = available.saturating_sub(target);
        let mut src: Option<Source> = None;
        for (c, w) in self.calcs.iter_mut().zip(self.worked.iter_mut()).rev() {
            let take = excess.min(day_count(w));
            excess -= take;
            if take == 0 {
                continue;
            }
            let source = match &src {
                Some(s) => s.clone(),
                None => {
                    let s = if c.is_on() {
                        timesheet_source(env, emp, p)?
                    } else {
                        Source::Input
                    };
                    src = Some(s.clone());
                    s
                }
            };
            let cut = c.days("timesheetCut", i64::from(take), || source);
            let v = c.sub(w, &cut);
            *w = c.because(v, || {
                Reason::new(why::TIMESHEET_DAYS)
                    .param("timesheet", Value::days(i64::from(target)))
                    .param("calendar", Value::days(i64::from(available)))
            });
        }
        Ok(SheetDays::Used)
    }
}

/// The whole number of days of a value.
fn day_count(v: &Val) -> u32 {
    // saturate: a count of days, non-negative by construction, fits the type
    rust_decimal::prelude::ToPrimitive::to_u32(&v.decimal()).unwrap_or(0)
}

/// The worked days in `from..=to`: `days` working days (of the calendar or of the schedule) minus
/// the working days of the absences, one operand per absence document (a day covered by two
/// overlapping absences is subtracted once).
fn worked_days_t(
    env: &Env<'_>,
    c: &mut Calc,
    emp: &Employee,
    from: NaiveDate,
    to: NaiveDate,
    working: u32,
    is_working: impl Fn(NaiveDate) -> bool,
) -> Result<Val> {
    let mut w = c.days("workingDays", i64::from(working), || {
        Source::calendar(from, to)
    });
    let mut counted: BTreeSet<NaiveDate> = BTreeSet::new();
    for a in env.salary_absences(&emp.id)? {
        let mut n = 0i64;
        for d in each_day(a.from.max(from), a.to.min(to)) {
            if is_working(d) && counted.insert(d) {
                n += 1;
            }
        }
        if n == 0 {
            continue;
        }
        let on = c.is_on();
        let absent = c.days("absentDays", n, || {
            if on {
                doc_source(env.ctx, &a.doc)
            } else {
                Source::Input
            }
        });
        w = c.sub(&w, &absent);
    }
    Ok(w)
}

/// Salary for the working days of `range` (within month `p`), by segments with constant terms:
/// working days of the production calendar minus absences. A timesheet for the month (`sheet`,
/// worked days of the whole month) replaces the calendar: days not worked according to the
/// timesheet are taken off the segments from the end of the month.
#[expect(
    clippy::too_many_arguments,
    reason = "the separate inputs of one step, grouping them is a separate refactor"
)]
pub(crate) fn salary_in_range(
    env: &Env<'_>,
    salary_kind: Id,
    emp: &Employee,
    tl: &Timeline,
    p: Period,
    range: (NaiveDate, NaiveDate),
    sheet: Option<u32>,
    on: bool,
) -> Result<SalaryCalc> {
    let sch = env.schedules(&emp.id)?;
    // The pay system from the terms on the first day (no order changes it yet).
    let basis = tl.dims_on(emp, range.0).into_value().pay_basis;
    if basis.is_hourly() || !sch.is_default_five_day(emp, tl, range.0, range.1) {
        let month = SalaryMonth {
            env,
            kind: salary_kind,
            emp,
            tl,
            p,
            on,
        };
        return salary_by_schedule(month, range, sheet);
    }
    let norm = env.cal.month_norm(p);
    let mut out = SalaryCalc {
        norm,
        ..Default::default()
    };
    let parts: Vec<(NaiveDate, NaiveDate, Terms, Option<Id>)> = tl.clip_sourced(range.0, range.1);
    let mut days = days_of_parts(env, emp, &parts, on)?;
    let summarized = sch.of(emp, tl, range.1).summarized;
    let sheet_days = days.cut(env, &emp.id, p, sheet, summarized)?;
    let short = short_days_of(env, emp, tl, p, sheet)?;
    let mut tc = calc_of(on);
    let mut pays = Vec::new();
    for ((from, to, terms, order), (dc, w)) in parts
        .into_iter()
        .zip(days.calcs.into_iter().zip(days.worked))
    {
        let worked = day_count(&w);
        out.last_salary = terms.salary;
        if worked == 0 {
            continue;
        }
        let days_trace = dc.finish(rule::WORKED_DAYS, &w);
        let month = (p.first_day(), p.last_day());
        if !terms.salary.is_positive() {
            let traces = if on {
                let norm = norm_trace(norm, month, None);
                time_traces(env, emp, order, terms.rate, (days_trace, norm))
            } else {
                RowTraces::default()
            };
            out.unpaid.push(UnpaidPart {
                days: worked,
                rate: terms.rate,
                traces,
            });
            continue;
        }
        let time = Worked {
            days: worked,
            short: short.between(from, to),
        };
        let pay = part_pay_t(
            &mut tc,
            (env, emp),
            (&terms, order),
            (days_trace.clone(), time),
            (norm, month),
        );
        let amount = pay.amount();
        let row = part_row(
            (emp, salary_kind, p),
            (from, to),
            &terms,
            (time, norm),
            amount,
            &sheet_days.note(),
        );
        if on {
            let shown = (days_trace.clone(), norm_trace(norm, month, None));
            let mut traces = monthly_traces((env, emp), (&terms, order), shown);
            traces.extend(short_days_trace(emp, month, time));
            out.traces.push(traces);
        }
        out.parts.push(PartTrace {
            rate: terms.rate,
            order,
            worked: time,
            days: days_trace,
            share_norm: norm,
            hours: None,
        });
        out.total += amount;
        out.share += part_share(terms.rate, time, norm);
        out.worked += worked;
        out.rows.push(row);
        pays.push(pay);
    }
    out.total_trace = finish_total(tc, &pays);
    Ok(out)
}

/// The traces of a row of the monthly salary in full: the terms, the days and the norm.
fn monthly_traces(
    (env, emp): (&Env<'_>, &Employee),
    (terms, order): (&Terms, Option<Id>),
    (days, norm): (Option<Trace>, Option<Trace>),
) -> RowTraces {
    let salary = MonthSalary {
        amount: terms.salary,
        longer: None,
    };
    let basis = PayBasis::Monthly;
    filled_traces(env, emp, order, (terms, salary), basis, days, norm, None)
}

/// The days worked of every part of the range.
fn days_of_parts(
    env: &Env<'_>,
    emp: &Employee,
    parts: &[(NaiveDate, NaiveDate, Terms, Option<Id>)],
    on: bool,
) -> Result<DaysOfParts> {
    let mut days = DaysOfParts {
        calcs: Vec::new(),
        worked: Vec::new(),
    };
    for (from, to, _, _) in parts {
        let mut c = calc_of(on);
        let working = env.cal.working_days(*from, *to);
        let w = worked_days_t(env, &mut c, emp, *from, *to, working, |d| {
            env.cal.is_working_day(d)
        })?;
        days.calcs.push(c);
        days.worked.push(w);
    }
    Ok(days)
}

/// The salary of the days of a part.
fn part_pay_t(
    tc: &mut Calc,
    (env, emp): (&Env<'_>, &Employee),
    (terms, order): (&Terms, Option<Id>),
    (days_trace, worked): (Option<Trace>, Worked),
    (norm, month): (u32, (NaiveDate, NaiveDate)),
) -> Val {
    let (salary, rate, d, n) = (
        tc.amount("salary", terms.salary, || {
            terms_source(env, emp, order, "salary")
        }),
        tc.coef("workRate", terms.rate.value(), || {
            terms_source(env, emp, order, "workRate")
        }),
        tc.child("days", days_trace, Value::days(i64::from(worked.days))),
        tc.days("normDays", i64::from(norm), || {
            Source::calendar(month.0, month.1)
        }),
    );
    let d = worked.time_t(tc, d, || timesheet_cells(emp, month));
    rules::salary_for_days_t(tc, &salary, &rate, &d, &n)
}

/// The hours of the timesheet the days worked in part come from.
fn timesheet_cells(emp: &Employee, month: (NaiveDate, NaiveDate)) -> Source {
    Source::register(crate::hr::WORKED_TIME)
        .filter("employee", emp.id)
        .filter("actionPeriod", Period::of(month.0))
}

/// The trace of the part of the days not worked, a cell of its own in the row; `None` when every
/// day is worked in full.
fn short_days_trace(
    emp: &Employee,
    month: (NaiveDate, NaiveDate),
    worked: Worked,
) -> Option<(&'static str, Trace)> {
    let short = worked.short_days()?;
    let mut c = Calc::on();
    let v = c.operand(
        "shortDays",
        short.decimal(),
        Unit::Days,
        timesheet_cells(emp, month),
    );

    let trace = c.finish(rule::SALARY_BY_DAYS, &v)?;
    Some((AccrualLine::F.short_days.name(), trace))
}

/// The days of the month worked in part; none when the days are not taken from a timesheet (the
/// first half of the month).
fn short_days_of(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    p: Period,
    sheet: Option<u32>,
) -> Result<ShortDays> {
    match sheet {
        Some(_) => ShortDays::of(env, emp, tl, p),
        None => Ok(ShortDays::default()),
    }
}

/// The salary row of a part.
fn part_row(
    (emp, salary_kind, p): (&Employee, Id, Period),
    (from, to): (NaiveDate, NaiveDate),
    terms: &Terms,
    (worked, norm): (Worked, u32),
    amount: Amount,
    sheet_note: &str,
) -> AccrualRow {
    let mut row = AccrualRow::new(emp.reference(), Ref::new(salary_kind), p, amount);
    row.from = Some(from);
    row.to = Some(to);
    row.days = i64::from(worked.days);
    row.short_days = worked.short_days();
    row.norm_days = Some(norm);
    row.work_rate = Some(terms.rate);
    row.base = Some(terms.salary);
    row.note = format!(
        "Оклад {} × ставка {} × {} / {norm} роб. дн.{}",
        fmt_amount(terms.salary),
        terms.rate.value().normalize(),
        worked.text(),
        sheet_note
    );
    row
}

/// The share of the month a part takes.
fn part_share(rate: WorkRate, worked: Worked, norm: u32) -> Exact {
    rules::time_share_of(rate, worked.time(), i64::from(norm))
}

/// The trace of the parts' salary (`payroll.salary_by_days`): the sum of their pay.
fn finish_total(mut tc: Calc, pays: &[Val]) -> Option<Trace> {
    if !tc.is_on() || pays.is_empty() {
        return None;
    }
    let total = if pays.len() == 1 {
        pays[0].clone()
    } else {
        tc.sum(pays)
    };
    tc.finish(rule::SALARY_BY_DAYS, &total)
}

/// The trace of the norm of working days of a month: the working days of the production calendar or
/// of the schedule (`schedule` is the reason for the schedule).
fn norm_trace(norm: u32, month: (NaiveDate, NaiveDate), schedule: Option<Reason>) -> Option<Trace> {
    let mut c = Calc::on();
    let n = c.days(
        "workingDays",
        i64::from(norm),
        Source::calendar(month.0, month.1),
    );
    let n = match schedule {
        Some(r) => c.because(n, r),
        None => n,
    };
    c.finish(rule::WORKED_DAYS, &n)
}

/// The traces of the working time of a part without a salary ([`UnpaidPart`]).
fn time_traces(
    env: &Env<'_>,
    emp: &Employee,
    order: Option<Id>,
    rate: WorkRate,
    (days, norm): (Option<Trace>, Option<Trace>),
) -> RowTraces {
    let mut c = Calc::on();
    let rate = c.coef(
        "workRate",
        rate.value(),
        terms_source(env, emp, order, "workRate"),
    );
    [
        ("days", days),
        ("normDays", norm),
        ("workRate", c.finish(rule::SALARY_BY_DAYS, &rate)),
    ]
    .into_iter()
    .filter_map(|(f, t)| t.map(|t| (f, t)))
    .collect()
}

/// The traces of the filled values of a salary row: `days`, `normDays`, `base`, `workRate` (the
/// terms from the order or the card) and, for an hourly row, `hours`.
#[expect(
    clippy::too_many_arguments,
    reason = "the separate traces of one row, as the fill writes them"
)]
fn filled_traces(
    env: &Env<'_>,
    emp: &Employee,
    order: Option<Id>,
    (terms, month): (&Terms, MonthSalary),
    basis: PayBasis,
    days: Option<Trace>,
    norm: Option<Trace>,
    hours: Option<Trace>,
) -> RowTraces {
    let mut c = Calc::on();
    let salary = match basis {
        PayBasis::Hourly => c.amount(
            "tariff",
            terms.salary,
            terms_source(env, emp, order, "salary"),
        ),
        PayBasis::Monthly => month.operand(&mut c, || terms_source(env, emp, order, "salary")),
    };
    let base = c.finish(rule::SALARY_BY_DAYS, &salary);
    let mut c = Calc::on();
    let rate = c.coef(
        "workRate",
        terms.rate.value(),
        terms_source(env, emp, order, "workRate"),
    );
    let work_rate = c.finish(rule::SALARY_BY_DAYS, &rate);
    [
        ("days", days),
        ("normDays", norm),
        ("base", base),
        ("workRate", work_rate),
        ("hours", hours),
    ]
    .into_iter()
    .filter_map(|(f, t)| t.map(|t| (f, t)))
    .collect()
}

/// The norm of working days of month `p` by the schedule of the segment starting on `from` (full
/// rate, all days).
fn schedule_norm_days(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    p: Period,
    from: NaiveDate,
) -> Result<u32> {
    let sch = env.schedules(&emp.id)?;
    let s = sch.of(emp, tl, from);
    Ok(if s.kind == crate::hr::ScheduleKind::Roster {
        sch.norm(&env.cal, emp, tl, p.first_day(), p.last_day())
            .days
    } else {
        s.norm(&env.cal, p.first_day(), p.last_day(), Decimal::ONE)
            .days
    })
}

/// The pay for the days `from..=to` (within month `p`) under the employment terms, as the salary
/// pays them when they are worked: salary × rate × working days / norm of the month (by the
/// production calendar or the schedule), or tariff × scheduled hours for an hourly employee. КЗпП
/// ч. 5 ст. 121: work on a business trip is paid «відповідно до умов, визначених трудовим або
/// колективним договором», not below the average earnings.
pub(crate) fn contract_pay(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    p: Period,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Amount> {
    let sch = env.schedules(&emp.id)?;
    let five_day = !tl.dims_on(emp, from).into_value().pay_basis.is_hourly()
        && sch.is_default_five_day(emp, tl, from, to);
    let mut total = Amount::ZERO;
    for (f, t, terms) in tl.clip(from, to) {
        if !terms.salary.is_positive() {
            continue;
        }
        if five_day {
            let worked = env.cal.working_days(f, t);
            total += rules::salary_for_days(
                terms.salary,
                terms.rate.value(),
                worked,
                env.cal.month_norm(p),
            );
            continue;
        }
        let mut worked = 0u32;
        let mut hours = Decimal::ZERO;
        for d in each_day(f, t) {
            let plan = sch.day(&env.cal, emp, tl, d);
            if plan.is_working() {
                worked += 1;
                hours += plan.hours.value() * terms.rate.value();
            }
        }
        total += if tl.dims_on(emp, f).into_value().pay_basis.is_hourly() {
            Amount::new(
                terms.salary.decimal()
                    * hours.round_dp_with_strategy(2, module_sdk_ledger::kernel::ROUNDING),
            )
        } else {
            let norm = schedule_norm_days(env, emp, tl, p, f)?;
            let salary = month_salary(env, emp, tl, f, terms.salary)?.amount;
            rules::salary_for_days(salary, terms.rate.value(), worked, norm)
        };
    }
    Ok(total)
}

/// The share of full working time for the days `from..=to` (within month `p`) when they are paid by
/// [`contract_pay`]: rate × working days / norm of the month, counted as the salary counts its
/// worked days (the production calendar or the schedule), so it is the share a salary row for those
/// days would have. Days of a business trip paid under the terms of the contract count as worked
/// time in the indexation share: ч. 5 ст. 121 КЗпП calls their pay «оплата праці за виконану
/// роботу», Порядок № 1078 п. 2 абз. 4 indexes it, and п. 4 абз. 6 reduces the indexation only
/// «пропорційно відпрацьованому … часу».
pub(crate) fn contract_share(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    p: Period,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Decimal> {
    let sch = env.schedules(&emp.id)?;
    let five_day = !tl.dims_on(emp, from).into_value().pay_basis.is_hourly()
        && sch.is_default_five_day(emp, tl, from, to);
    let mut share = Decimal::ZERO;
    for (f, t, terms) in tl.clip(from, to) {
        if !terms.salary.is_positive() {
            continue;
        }
        let (worked, norm) = if five_day {
            (env.cal.working_days(f, t), env.cal.month_norm(p))
        } else {
            let worked = each_day(f, t)
                .filter(|d| sch.day(&env.cal, emp, tl, *d).is_working())
                .day_count();
            (worked, schedule_norm_days(env, emp, tl, p, f)?)
        };
        share += rules::time_share(terms.rate.value(), i64::from(worked), i64::from(norm));
    }
    Ok(share)
}

/// Salary and minimum wage top-up due for a month under the current personnel data, and what
/// posted payroll documents accrued for it (salary, top-up and recalculations).
#[derive(Debug, Clone, PartialEq)]
pub struct MonthDue {
    pub salary: Amount,
    pub topup: Amount,
    pub accrued: Amount,
    pub worked: u32,
    pub norm: u32,
    pub last_salary: Amount,
    /// The employee has salary rows due for the month.
    pub has_salary: bool,
    /// With the recording on: the traces of `salary` (`payroll.salary_by_days`) and of `topup`
    /// (`payroll.min_wage_topup`, when there is one).
    pub salary_trace: Option<Trace>,
    pub topup_trace: Option<Trace>,
    /// The documents whose accruals make up `accrued`.
    pub accrued_by: Vec<Id>,
}

impl MonthDue {
    pub fn due(&self) -> Amount {
        self.salary + self.topup
    }
}

pub fn month_due(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    a: Period,
    facts: &[AccrualFact],
    docs: &PayrollDocs,
) -> Result<MonthDue> {
    month_due_t(env, emp, tl, a, (facts, docs), Amount::ZERO, false)
}

/// [`month_due`] with the traces of the salary and the top-up when `on`.
pub(crate) fn month_due_t(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    a: Period,
    (facts, docs): (&[AccrualFact], &PayrollDocs),
    pending: Amount,
    on: bool,
) -> Result<MonthDue> {
    let salary_kind = env.kinds.by_code(kind_codes::SALARY)?;
    let (accrued, compared, accrued_by) = accrued_of(env, a, (facts, docs));
    // The rows of the document being filled for this month compared with the minimum wage
    // ([`super::retro::retro_rows`]).
    let compared_other = pending + compared;
    let calc = salary_calc_t(env, salary_kind.id, emp, tl, a, on)?;
    let mut c = calc_of(on);
    let other = c.amount("otherCompared", compared_other, || {
        Source::register(crate::payroll::registers::payroll_accruals::ACCRUALS)
            .filter("employee", emp.id)
            .filter("actionPeriod", a)
    });
    let compared = if salary_kind.min_wage_compare {
        let s = c.child("salary", calc.total_trace.clone(), Value::money(calc.total));
        if compared_other.is_zero() {
            s
        } else {
            c.add(&other, &s)
        }
    } else {
        other
    };
    let hours = hourly_hours(&calc.rows);
    let month = (a.first_day(), a.last_day());
    let topup = if let Some(h) = hours {
        let mw = c.amount(
            "minWageHourly",
            rates::min_wage_hourly(env.ctx, a.first_day())?,
            || {
                norm_source(
                    env.ctx,
                    crate::payroll::model::norms::MIN_WAGE_HOURLY,
                    a.first_day(),
                )
            },
        );
        let items: Vec<Val> = calc
            .parts
            .iter()
            .filter_map(|p| p.hours.clone())
            .map(|(v, t)| c.child("hours", t, Value::hours(v)))
            .collect();
        let units = sum_of(&mut c, &items);
        debug_assert_eq!(units.decimal(), h);
        let t = rules::min_wage_topup_t(&mut c, &mw, &units, &compared);
        c.because(t, why::TOPUP_HOURLY)
    } else if calc.share.is_zero() {
        rules::taxes::zero_t(&mut c)
    } else {
        let mw = c.amount("minWage", rates::min_wage(env.ctx, a.first_day())?, || {
            norm_source(env.ctx, keys::MIN_WAGE, a.first_day())
        });
        let share = share_t(&mut c, env, emp, &calc.parts, month);
        debug_assert_eq!(share.decimal(), calc.share.decimal());
        rules::min_wage_topup_t(&mut c, &mw, &share, &compared)
    };
    let topup_amount = topup.amount();
    let topup_trace = if topup.is_zero() {
        None
    } else {
        c.finish(rule::MIN_WAGE_TOPUP, &topup)
    };
    Ok(MonthDue {
        salary: calc.total,
        topup: topup_amount,
        accrued,
        worked: calc.worked,
        norm: calc.norm,
        last_salary: calc.last_salary,
        has_salary: !calc.rows.is_empty(),
        salary_trace: calc.total_trace,
        topup_trace,
        accrued_by,
    })
}

/// What the payroll documents of the month `a` accrued for the time worked, the other pays compared
/// with the minimum wage, and the documents of the first.
fn accrued_of(
    env: &Env<'_>,
    a: Period,
    (facts, docs): (&[AccrualFact], &PayrollDocs),
) -> (Amount, Amount, Vec<Id>) {
    let mut accrued = Amount::ZERO;
    let mut compared_other = Amount::ZERO;
    let mut accrued_by: Vec<Id> = Vec::new();

    for f in facts
        .iter()
        .filter(|f| f.action == a && docs.ids.contains(&f.recorder))
    {
        let Some(k) = env.kinds.get(&f.kind) else {
            continue;
        };
        match k.method {
            Method::Salary | Method::Topup | Method::Retro | Method::AdvanceOffset => {
                accrued += f.amount;
                if !accrued_by.contains(&f.recorder) {
                    accrued_by.push(f.recorder);
                }
            }
            Method::Vacation
            | Method::SickEmployer
            | Method::SickPfu
            | Method::Compensation
            | Method::Benefit
            | Method::Indexation
            | Method::Maternity
            | Method::Gph
            | Method::Overtime
            | Method::Night
            | Method::Evening
            | Method::Weekend
            | Method::Allowance
            | Method::PieceWork
            | Method::AverageOther
            | Method::Severance
            | Method::Idle
            | Method::Manual
            | Method::DelayCompensation
            | Method::ForcedAbsence
            | Method::LowerPaidDifference => {
                if k.min_wage_compare {
                    compared_other += f.amount;
                }
            }
        }
    }
    // The offset takes back the piece-rate pay of the first half too, not only its salary: that part
    // is no accrual of the salary, and the month compares the piece-rate pay once.
    if let Some((kind, piece)) = offset_piece_work(env, a, (facts, docs)) {
        accrued += piece;
        if kind.min_wage_compare {
            compared_other += -piece;
        }
    }
    (accrued, compared_other, accrued_by)
}

/// The piece-rate pay of the first half of the month `a` that the offset of the monthly payroll
/// took back ([`super::rows::advance_offsets`]). The monthly payroll accrues the orders of the whole
/// month again, so the facts of the month hold this pay twice and once with the minus.
///
/// `None` without such pay or without its offset: the pay stands in the facts once.
pub(crate) fn offset_piece_work<'k>(
    env: &'k Env<'_>,
    a: Period,
    (facts, docs): (&[AccrualFact], &PayrollDocs),
) -> Option<(&'k AccrualKind, Amount)> {
    let (mut offset, mut salary, mut piece) = (Amount::ZERO, Amount::ZERO, Amount::ZERO);
    let mut kind = None;
    for f in facts
        .iter()
        .filter(|f| f.action == a && docs.ids.contains(&f.recorder))
    {
        let Some(k) = env.kinds.get(&f.kind) else {
            continue;
        };
        if k.method == Method::AdvanceOffset {
            offset += -f.amount;
        } else if k.method == Method::Salary && docs.is_first_half(&f.recorder) {
            salary += f.amount;
        } else if k.method == Method::PieceWork && docs.is_first_half(&f.recorder) {
            piece += f.amount;
            kind = Some(k);
        }
    }

    let taken_back = (offset - salary).max(Amount::ZERO).min(piece);
    kind.map(|k| (k, taken_back))
}

/// The sum of the items as one node (the item itself when there is only one).
pub(crate) fn sum_of(c: &mut Calc, items: &[Val]) -> Val {
    match items {
        [one] => one.clone(),
        _ => c.sum(items),
    }
}

/// The working time share of the parts of a month: `Σ workRate × days / normDays`, with the worked
/// days as nested traces.
fn share_t(
    c: &mut Calc,
    env: &Env<'_>,
    emp: &Employee,
    parts: &[PartTrace],
    month: (NaiveDate, NaiveDate),
) -> Val {
    let mut shares = Vec::new();
    for part in parts {
        let rate = c.coef("workRate", part.rate.value(), || {
            terms_source(env, emp, part.order, "workRate")
        });
        let days = c.child(
            "days",
            part.days.clone(),
            Value::days(i64::from(part.worked.days)),
        );
        let days = part.worked.time_t(c, days, || timesheet_cells(emp, month));
        let norm = c.days("normDays", i64::from(part.share_norm), || {
            Source::calendar(month.0, month.1)
        });
        shares.push(rules::time_share_t(c, &rate, &days, &norm));
    }
    c.sum(&shares)
}

/// The hours of the hourly-paid salary rows (`None` when the rows are not paid by the hour): with
/// hourly pay the guarantee is the hourly minimum wage × the hours worked (ст. 3-1 Закону «Про
/// оплату праці», останній абзац).
pub(crate) fn hourly_hours<'a>(rows: impl IntoIterator<Item = &'a AccrualRow>) -> Option<Decimal> {
    let hours: Vec<_> = rows.into_iter().filter_map(|r| r.hours).collect();
    ((!hours.is_empty()).then(|| hours.into_iter().sum::<Hours>())).map(Hours::value)
}

/// The source of a cell of the accruals.
pub(crate) fn cell(i: usize, field: &str) -> Source {
    Source::field(format!("{T_ACCRUALS}/{i}/{field}"))
}

/// The pay systems of the employees of salary rows, from each employee's terms on the first day of
/// the row ([`crate::hr::Timeline::dims_on`]); each employee is loaded once.
pub(crate) struct RowBasis<'e> {
    env: &'e Env<'e>,
    p: Period,
    loaded: std::collections::HashMap<Id, (Employee, Timeline)>,
}

impl<'e> RowBasis<'e> {
    pub(crate) fn new(env: &'e Env<'e>, p: Period) -> Self {
        RowBasis {
            env,
            p,
            loaded: std::collections::HashMap::new(),
        }
    }

    /// The system of pay of `row`; a row without an employee is computed as a salary (its
    /// amount is kept when the cells do not give it, [`salary_row_t`]).
    pub(crate) fn of(&mut self, row: &Row) -> Result<PayBasis> {
        let f = AccrualLine::F;
        let Some(emp) = row.read(f.employee)? else {
            return Ok(PayBasis::Monthly);
        };
        let on = row.read(f.date_from)?.unwrap_or_else(|| self.p.first_day());
        let id = emp.id();
        if !self.loaded.contains_key(&id) {
            let e = Employee::load(self.env.ctx, &id)?;
            let tl = Timeline::load(self.env.ctx, &self.env.org, &e)?;
            self.loaded.insert(id, (e, tl));
        }
        let (e, tl) = &self.loaded[&id];
        Ok(tl.dims_on(e, on).into_value().pay_basis)
    }
}

/// The amount of a salary row from its cells (row `i` of the accruals), computed by the pay system
/// of its terms: `round2(tariff × hours)` for an hourly row ([`rules::hourly_pay_t`]),
/// `round2(base × workRate × days / normDays)` for a salary row ([`rules::salary_for_days_t`]).
/// `None` when the cells do not give it (an hourly row without hours, no base or norm), and the
/// amount is kept as entered. An hourly row is never computed as a salary: the first half would
/// give «150,00 × 10 / 21 = 71,43» instead of «80 год × 150,00 = 12 000,00».
pub(crate) fn salary_row_t(c: &mut Calc, row: &Row, i: usize, basis: PayBasis) -> Option<Val> {
    let f = AccrualLine::F;
    let base = row.read(f.base);
    if basis.is_hourly() {
        let (Ok(Some(hours)), Ok(Some(base))) = (row.read(f.hours), base) else {
            return None;
        };
        let tariff = c.amount("tariff", base, || cell(i, f.base.name()));
        let h = c.operand("hours", hours.value(), Unit::Hours, || {
            cell(i, f.hours.name())
        });
        return Some(rules::hourly_pay_t(c, &tariff, &h));
    }
    let (Ok(Some(norm)), Ok(Some(base)), Ok(days), Ok(work_rate)) = (
        row.read(f.norm_days),
        base,
        row.read(f.days),
        row.read(f.work_rate),
    ) else {
        return None;
    };
    if norm <= 0 {
        return None;
    }
    // saturate: a blank «Дні» in a salary row means no worked days, and the salary for 0 days is 0
    let days = days.unwrap_or(0);
    let salary = c.amount("salary", base, || cell(i, f.base.name()));
    // A blank «Ставка» means the full rate.
    let rate = match work_rate {
        Some(w) => c.coef("workRate", w.value(), || cell(i, f.work_rate.name())),
        None => c.operand("workRate", dec!(1), Unit::Coef, Source::Constant),
    };
    let d = c.days("days", days, || cell(i, f.days.name()));
    let d = if days < 0 {
        let zero = c.constant("zeroDays", Decimal::ZERO, Unit::Days);
        c.max(&d, &zero)
    } else {
        d
    };
    let short = row.read(f.short_days).ok()?;
    let d = time_t(c, d, short, || cell(i, f.short_days.name()));
    let n = c.days("normDays", norm, || cell(i, f.norm_days.name()));
    Some(rules::salary_for_days_t(c, &salary, &rate, &d, &n))
}
