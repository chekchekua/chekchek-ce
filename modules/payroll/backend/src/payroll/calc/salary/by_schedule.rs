//! Salary of an employee on a schedule other than the five-day 40-hour week, or paid by the hour
//! ([`salary_by_schedule`]). It uses the working days of the schedule (`Schedules::day`) instead of
//! the production calendar, and the norm of the month by the schedule. An hourly employee gets the
//! hours (from the v2 timesheet, else from the schedule) × the tariff of the terms.

use chrono::NaiveDate;
use module_sdk_ledger::kernel::trace::{Calc, Reason, Source, Trace, Unit, Val, Value};
use module_sdk_ledger::kernel::{Exact, Hours};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use super::{
    DaysOfParts, MonthSalary, PartTrace, RowTraces, SalaryCalc, SheetDays, UnpaidPart, Worked,
    calc_of, day_count, filled_traces, finish_total, month_salary, norm_trace, schedule_norm_days,
    short_days_of, short_days_trace, terms_source, time_traces, timesheet_cells, timesheet_source,
    worked_days_t,
};
use crate::domain::text::fmt_amount;
use crate::hr::{Employee, PayBasis, SheetHours, Terms, Timeline, days as each_day};
use crate::payroll::calc::late_idle::salary_hours;
use crate::payroll::calc::{AccrualRow, Env};
use crate::payroll::domain::rules;
use crate::payroll::domain::rules::pay_reasons as why;
use crate::payroll::explain::salary as rule;

/// The employee and the month whose salary is computed.
#[derive(Clone, Copy)]
pub(super) struct SalaryMonth<'a> {
    pub env: &'a Env<'a>,
    /// The kind of accrual «Оклад».
    pub kind: Id,
    pub emp: &'a Employee,
    pub tl: &'a Timeline,
    pub p: Period,
    /// Whether the traces are recorded.
    pub on: bool,
}

/// A part of the month under one set of employment terms.
struct Part {
    from: NaiveDate,
    to: NaiveDate,
    terms: Terms,
    /// The HR order of the terms (`None` if they come from the card).
    order: Option<Id>,
    basis: PayBasis,
    hours: Hours,
    /// For an hourly part, the days of the timesheet that have hours (the days of its row come from
    /// the same cells as its hours); `None` means the days of the schedule.
    sheet_days: Option<u32>,
    norm: u32,
}

/// The pay of a part.
struct PartPay {
    value: Val,
    note: String,
    hours: Option<(Hours, Option<Trace>)>,
}

/// `range`: the days of the month to pay; `sheet`: the worked days of the whole month by the
/// timesheet.
pub(super) fn salary_by_schedule(
    month: SalaryMonth<'_>,
    range: (NaiveDate, NaiveDate),
    sheet: Option<u32>,
) -> Result<SalaryCalc> {
    let SalaryMonth {
        env, emp, tl, p, ..
    } = month;
    let sheet_hours = salary_hours(env, emp, tl, p)?;
    let (parts, mut days) = month.parts(range, sheet_hours.as_ref())?;
    let summarized = env.schedules(&emp.id)?.of(emp, tl, range.1).summarized;
    let cut = days.cut(env, &emp.id, p, sheet, summarized)?;
    let short = short_days_of(env, emp, tl, p, sheet)?;

    let mut out = SalaryCalc::default();
    let mut calc = calc_of(month.on);
    let mut pays = Vec::new();
    for (part, (days_calc, worked)) in parts
        .into_iter()
        .zip(days.calcs.into_iter().zip(days.worked))
    {
        let salary = month.salary_of(&part)?;
        out.last_salary = salary.amount;
        out.norm = part.norm;
        let worked_days = part.sheet_days.unwrap_or_else(|| day_count(&worked));
        let days_trace = days_calc.finish(rule::WORKED_DAYS, &worked);
        if !part.terms.salary.is_positive() {
            out.unpaid
                .push(month.unpaid(&part, worked_days, days_trace));
            continue;
        }
        let worked = Worked {
            days: worked_days,
            short: short.between(part.from, part.to),
        };
        let pay = if part.basis.is_hourly() {
            if !part.hours.is_positive() {
                continue;
            }
            month.pay_by_hours(&mut calc, &part, sheet_hours.is_some())?
        } else {
            if worked_days == 0 {
                continue;
            }
            let days = (worked, days_trace.clone());
            month.pay_by_days(&mut calc, &part, salary, days, cut)?
        };
        month.push(&mut out, &part, salary, (worked, days_trace), &pay);
        pays.push(pay.value);
    }
    out.total_trace = finish_total(calc, &pays);
    Ok(out)
}

impl SalaryMonth<'_> {
    /// The parts of `range` with their hours, and the working days of each by the schedule.
    fn parts(
        self,
        range: (NaiveDate, NaiveDate),
        sheet: Option<&SheetHours>,
    ) -> Result<(Vec<Part>, DaysOfParts)> {
        let SalaryMonth {
            env, emp, tl, p, ..
        } = self;
        let schedules = env.schedules(&emp.id)?;
        let is_working = |d| schedules.day(&env.cal, emp, tl, d).is_working();
        let mut parts = Vec::new();
        let mut days = DaysOfParts {
            calcs: Vec::new(),
            worked: Vec::new(),
        };
        for (from, to, terms, order) in tl.clip_sourced(range.0, range.1) {
            let (working, scheduled) = self.by_plan(from, to, &terms)?;
            let basis = tl.dims_on(emp, from).into_value().pay_basis;
            let hours = match sheet {
                Some(sh) => sh.worked_by_date.range(from..=to).map(|(_, h)| *h).sum(),
                None => scheduled.decimal(),
            };
            let sheet_days = sheet
                .filter(|_| basis.is_hourly())
                .map(|sh| days_with_hours(sh, from, to));

            let mut c = calc_of(self.on);
            let w = worked_days_t(env, &mut c, emp, from, to, working, is_working)?;
            let w = c.because(w, why::BY_SCHEDULE);
            days.calcs.push(c);
            days.worked.push(w);
            parts.push(Part {
                from,
                to,
                terms,
                order,
                basis,
                hours: Hours::new(
                    hours.round_dp_with_strategy(2, module_sdk_ledger::kernel::ROUNDING),
                ),
                sheet_days,
                norm: schedule_norm_days(env, emp, tl, p, from)?,
            });
        }
        Ok((parts, days))
    }

    /// The working days of `from..=to` by the schedule and the hours of those without an absence.
    fn by_plan(self, from: NaiveDate, to: NaiveDate, terms: &Terms) -> Result<(u32, Exact)> {
        let schedules = self.env.schedules(&self.emp.id)?;
        let absences = self.env.salary_absences(&self.emp.id)?;
        let mut working = 0u32;
        let mut hours = Exact::ZERO;
        for d in each_day(from, to) {
            let plan = schedules.day(&self.env.cal, self.emp, self.tl, d);
            if !plan.is_working() {
                continue;
            }
            working += 1;
            if !absences.iter().any(|a| a.from <= d && d <= a.to) {
                hours += Exact::new(plan.hours.value() * terms.rate.value());
            }
        }
        Ok((working, hours))
    }

    fn salary_of(self, part: &Part) -> Result<MonthSalary> {
        if part.basis.is_hourly() {
            return Ok(MonthSalary {
                amount: part.terms.salary,
                longer: None,
            });
        }
        month_salary(self.env, self.emp, self.tl, part.from, part.terms.salary)
    }

    fn pay_by_hours(self, c: &mut Calc, part: &Part, by_timesheet: bool) -> Result<PartPay> {
        let trace = if self.on {
            self.hours_trace(part, by_timesheet)?
        } else {
            None
        };
        let tariff = c.amount("tariff", part.terms.salary, || {
            terms_source(self.env, self.emp, part.order, "salary")
        });
        let hours = c.child("hours", trace.clone(), Value::hours(part.hours.value()));
        Ok(PartPay {
            value: rules::hourly_pay_t(c, &tariff, &hours),
            note: format!(
                "Погодинна оплата: {} год × {} грн{}",
                part.hours.value().normalize(),
                fmt_amount(part.terms.salary),
                if by_timesheet {
                    " (за табелем)"
                } else {
                    ""
                }
            ),
            hours: Some((part.hours, trace)),
        })
    }

    fn hours_trace(self, part: &Part, by_timesheet: bool) -> Result<Option<Trace>> {
        let (source, reason) = if by_timesheet {
            let source = timesheet_source(self.env, &self.emp.id, self.p)?;
            (source, why::TIMESHEET_HOURS)
        } else {
            (Source::calendar(part.from, part.to), why::BY_SCHEDULE)
        };
        let mut c = Calc::on();
        let hours = c.operand("hours", part.hours.value(), Unit::Hours, || source);
        let hours = c.because(hours, reason);
        Ok(c.finish(rule::WORKED_DAYS, &hours))
    }

    fn pay_by_days(
        self,
        c: &mut Calc,
        part: &Part,
        salary: MonthSalary,
        (worked, days_trace): (Worked, Option<Trace>),
        cut: SheetDays,
    ) -> Result<PartPay> {
        let SalaryMonth {
            env, emp, tl, p, ..
        } = self;
        let source = |field: &str| terms_source(env, emp, part.order, field);
        let salary_v = salary.operand(c, || source("salary"));
        let rate = c.coef("workRate", part.terms.rate.value(), || source("workRate"));
        let days = c.child("days", days_trace, Value::days(i64::from(worked.days)));
        let days = worked.time_t(c, days, || {
            timesheet_cells(emp, (p.first_day(), p.last_day()))
        });
        let norm = c.days("normDays", i64::from(part.norm), || {
            Source::calendar(p.first_day(), p.last_day())
        });
        Ok(PartPay {
            value: rules::salary_for_days_t(c, &salary_v, &rate, &days, &norm),
            note: format!(
                "Оклад {} × ставка {} × {} / {} роб. дн. за графіком «{}»{}",
                salary.text(),
                part.terms.rate.value().normalize(),
                worked.text(),
                part.norm,
                env.schedules(&emp.id)?.of(emp, tl, part.from).name,
                cut.note()
            ),
            hours: None,
        })
    }

    /// The time of a part without a salary.
    fn unpaid(self, part: &Part, days: u32, days_trace: Option<Trace>) -> UnpaidPart {
        let SalaryMonth { env, emp, p, .. } = self;
        let traces = if self.on {
            let by_schedule = Some(Reason::new(why::BY_SCHEDULE));
            let norm = norm_trace(part.norm, (p.first_day(), p.last_day()), by_schedule);
            time_traces(env, emp, part.order, part.terms.rate, (days_trace, norm))
        } else {
            RowTraces::default()
        };
        UnpaidPart {
            days,
            rate: part.terms.rate,
            traces,
        }
    }

    /// Adds the row of a paid part with its traces to `out`.
    fn push(
        self,
        out: &mut SalaryCalc,
        part: &Part,
        salary: MonthSalary,
        (worked, days_trace): (Worked, Option<Trace>),
        pay: &PartPay,
    ) {
        let SalaryMonth { env, emp, p, .. } = self;
        let amount = pay.value.amount();
        let mut row = AccrualRow::new(emp.reference(), Ref::new(self.kind), p, amount);
        row.from = Some(part.from);
        row.to = Some(part.to);
        row.days = i64::from(worked.days);
        row.short_days = worked.short_days();
        row.norm_days = Some(part.norm);
        row.work_rate = Some(part.terms.rate);
        row.base = Some(salary.amount);
        row.hours = pay.hours.as_ref().map(|(hours, _)| *hours);
        row.note.clone_from(&pay.note);

        if self.on {
            let by_schedule = Some(Reason::new(why::BY_SCHEDULE));
            let month = (p.first_day(), p.last_day());
            let mut traces = filled_traces(
                env,
                emp,
                part.order,
                (&part.terms, salary),
                part.basis,
                days_trace.clone(),
                norm_trace(part.norm, month, by_schedule),
                pay.hours.as_ref().and_then(|(_, trace)| trace.clone()),
            );
            traces.extend(short_days_trace(emp, month, worked));
            out.traces.push(traces);
        }
        let share_norm = part.norm.max(1);
        out.parts.push(PartTrace {
            rate: part.terms.rate,
            order: part.order,
            worked,
            days: days_trace,
            share_norm,
            hours: pay
                .hours
                .as_ref()
                .map(|(hours, trace)| (hours.value(), trace.clone())),
        });
        out.total += amount;
        out.share += rules::time_share_of(part.terms.rate, worked.time(), i64::from(share_norm));
        out.worked += worked.days;
        out.rows.push(row);
    }
}

fn days_with_hours(sheet: &SheetHours, from: NaiveDate, to: NaiveDate) -> u32 {
    let mut days = 0;
    for (_, h) in sheet.worked_by_date.range(from..=to) {
        if h.is_sign_positive() && !h.is_zero() {
            days += 1;
        }
    }
    days
}
