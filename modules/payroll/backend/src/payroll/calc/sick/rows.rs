//! The accrual rows of the sick leaves a month accrues ([`sick_rows_t`]): the percent
//! ([`percent_of`]), the days of each payer ([`PaidLeave`]) and the row of each month of action.

use std::collections::BTreeMap;

use chrono::{Days, NaiveDate};
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kernel::trace::{Calc, DocRef, Reason, Source, Val, Value};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use super::accrual_month::{accrual_month, assignment_note};
use super::{
    LeaveMarks, SickCase, care_days_limit_reason, fund_first_day_reason, isolation_of,
    month_part_t, sick_terms,
};
use crate::hr::{Absence, EMPLOYEE, Employee, Timeline, calendar_days, split_by_month};
use crate::payroll::calc::average::{AverageInputs, MonthCap, PaidAverage, benefit_month_cap};
use crate::payroll::calc::salary::{RowTraces, calc_of};
use crate::payroll::calc::{AccrualRow, Env, History};
use crate::payroll::documents::sick_leave::{
    PERCENT_NEEDED, cause_label, full_pay::full_pay, unaccrued_base_error,
};
use crate::payroll::domain::rules::average::{avg_reasons as r, daily_share};
use crate::payroll::explain::average as rule;
use crate::payroll::model::catalogs::accrual_kind::{SickPercent, kind_codes, sick_pay_percent_of};

/// The sick pay rows for the sick leaves accrued in month `p` ([`accrual_month`]), with the traces
/// of the values of every row when `on`: the explanation of the rows that the fill of `payroll.accrual` sets
/// (`DocumentType::explain_filled`, origin `FILL`). The amount (rule `payroll.sick_pay`) is the
/// arithmetic `average × days × percent / 100`, rounded once, with the daily average nested. The
/// other traces cover the daily average to the kopeck in `base` (`payroll.average_1266`, as
/// `avgDaily` of the sick leave) and the sources of the calendar days and of the percentage (the
/// sick leave or the card).
///
/// The sick pay is paid on the nearest payday after it is assigned (п. 1 ч. 2 ст. 24 Закону
/// № 1105-XIV). The first days are at the employer's expense (абз. 2 ч. 2 ст. 15: 5 calendar days
/// of an illness, an injury or a self-isolation). From the
/// 6th day (and from the first day for other causes), the employer at the main place of work
/// assigns and pays the benefit at the expense of the Pension Fund (ч. 1 і 3 ст. 22, ст. 26
/// Закону № 1105-XIV: the Fund finances the insurer on its заява-розрахунок): Дт 378 (ПФУ) Кт
/// 663. Both parts are wages for PDFO and the military levy, and the employer charges ESV on
/// both at its own expense (абз. 7 п. 1 ч. 1 ст. 4, абз. 2 п. 1 ч. 1 ст. 7 Закону № 2464-VI).
/// The Fund pays directly only in the cases of абз. 3–5 ч. 1 ст. 22 (liquidation without a
/// successor, a closed sole proprietor, an insurer that cannot be found), which this program
/// does not handle.
pub fn sick_rows_t(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    p: Period,
    facts: &History,
    on: bool,
) -> Result<Vec<(AccrualRow, RowTraces)>> {
    let absences = env.absences(&emp.id)?;
    let mut leaves = Vec::new();
    for leave in absences.of(&emp.id).filter(|a| a.is_sick()) {
        if accrual_month(env.ctx, &env.org, leave)? == p {
            leaves.push(leave);
        }
    }
    // No sick leave of the month, so there is no average and the initial data are not read.
    if leaves.is_empty() {
        return Ok(Vec::new());
    }
    let norm_hours = env.norm_hours(emp, tl);
    let inputs = AverageInputs {
        cal: &env.cal,
        kinds: &env.kinds,
        employee: emp,
        timeline: tl,
        absences: &absences,
        facts: facts.averaged(env)?,
        annual_bonus: env.policy(p)?.annual_bonus_avg_method,
        history_from: env.history_from,
        schedule_day: None,
        payroll_months: None,
        norm_hours: &norm_hours,
    };
    let payers = Payers {
        employer: env.kinds.by_code(kind_codes::SICK_EMPLOYER)?.id,
        pfu: env.kinds.by_code(kind_codes::SICK_PFU)?.id,
    };

    let mut out = Vec::new();
    for leave in leaves {
        // A continuation belongs to the case of its primary leave: its average and the employer's
        // days are those of the case.
        let marks = LeaveMarks::of_doc(env.ctx, &leave.doc)?;
        let dates = ((leave.from, leave.to), leave.cause.as_str());
        let terms = sick_terms(env.ctx, &absences, (emp, &leave.doc), dates, marks)?;
        let Some(avg) = average_of_case(env, &inputs, leave, &terms.case)? else {
            continue;
        };
        let (percent, percent_src) = percent_of(env, emp, leave, &avg, on)?;
        // Care for a sick child or a family member is paid for at most the number of days set by
        // law, and nobody pays the days after them (ч. 3, 4 ст. 15, until 2023 абз. 4 ч. 2 ст. 22
        // Закону № 1105-XIV; `sick_terms`).
        let Some(paid_to) = terms.paid_to else {
            continue;
        };
        let paid = PaidLeave {
            emp,
            leave,
            payers: &payers,
            employer_days: terms.employer_days,
            first_days_used: terms.first_days_used,
            paid_to,
            avg,
            percent,
            percent_src,
            // ч. 3 ст. 17 Закону № 1105-XIV: the benefit «в розрахунку на місяць» does not exceed
            // the maximum ESV base, as the sick leave computed it.
            month_cap: benefit_month_cap(env.ctx, leave.from)?,
            assignment: assignment_note(leave, p),
            on,
        };
        out.extend(paid.rows());
    }
    Ok(out)
}

/// The kinds of accrual of the two payers.
struct Payers {
    employer: Id,
    pfu: Id,
}

/// The average earnings of the case of a leave; `None` with less than a calendar month of
/// employment before the insured case (п. 27 Порядку № 1266): no benefit is computed, the accountant
/// enters by hand the amount determined outside the program.
fn average_of_case(
    env: &Env<'_>,
    inputs: &AverageInputs<'_>,
    leave: &Absence,
    case: &SickCase,
) -> Result<Option<PaidAverage>> {
    if case.hired_under_a_month(inputs.timeline).is_some() {
        return Ok(None);
    }
    // While a month of the base period of the case is not accrued, the payroll of the sick leave's
    // month fails as the sick leave does. The document warns about an unknown month before the start
    // of accounting.
    let result = case.average(env.ctx, inputs, leave.short_tenure)?;
    let received = env.ctx.document(&leave.doc)?.date;
    if let Some(text) = unaccrued_base_error(env.ctx, received, &result, false)? {
        return Err(Error::business(text));
    }
    Ok(Some(result.preliminary()))
}

/// The percent of the average paid for a leave and, while `on`, its source: the sick leave, else
/// the employee's card.
fn percent_of(
    env: &Env<'_>,
    emp: &Employee,
    leave: &Absence,
    avg: &PaidAverage,
    on: bool,
) -> Result<(Percent, Source)> {
    // A self-isolation: the percent of the law regardless of the tenure (ч. 2 ст. 17 Закону
    // № 1105-XIV), as the sick leave computed it.
    if let Some((percent, source)) = isolation_of(env, emp, &leave.doc, &leave.cause, leave.from)? {
        return Ok((percent, if on { source } else { Source::Input }));
    }

    let source = if !on {
        Source::Input
    } else if leave.percent.is_some() {
        let d = env.ctx.document(&leave.doc)?;
        Source::document_field(DocRef::new(d.id, d.doc_type, d.number, d.date), "percent")
    } else {
        Source::catalog(EMPLOYEE, emp.id, "sickPayPercent")
    };
    // Without its own percent: a category paid regardless of the tenure.
    if leave.percent.is_none() && full_pay(env.ctx, emp, leave.from)? {
        let full = SickPercent::Full.pay_percent(env.ctx, leave.from)?;
        return Ok((full.into(), source));
    }
    // The band of the sick leave or of the card: the percentage of the scale on the first day. A
    // sick leave written before the percent became its own takes the percent of the card.
    if let Some(band) = leave.percent.or(emp.sick_percent) {
        let band = Exact::new(band.value());
        let percent = sick_pay_percent_of(env.ctx, band, leave.from)?;
        return Ok((Percent::new(percent.decimal()), source));
    }
    // Any percent of no earnings is nothing.
    if avg.daily.is_zero() {
        return Ok((Percent::ZERO, source));
    }
    let d = env.ctx.document(&leave.doc)?;
    Err(Error::business(format!(
        "{PERCENT_NEEDED} у лікарняному № {} від {} або в картці працівника: {}",
        d.number,
        module_sdk_ledger::kernel::format_date_ua(d.date),
        emp.name,
    )))
}

/// A sick leave with the terms it is paid on.
struct PaidLeave<'a> {
    emp: &'a Employee,
    leave: &'a Absence,
    payers: &'a Payers,
    /// Only an illness, an injury and a self-isolation have employer's days (абз. 2 ч. 2 ст. 15
    /// Закону № 1105-XIV): the first days of the case, less those the earlier leaves had (абз. 2
    /// ч. 2 ст. 15: «перших п'яти днів тимчасової непрацездатності»).
    employer_days: i64,
    first_days_used: bool,
    paid_to: NaiveDate,
    avg: PaidAverage,
    percent: Percent,
    percent_src: Source,
    month_cap: Option<MonthCap>,
    /// What the note of a row says of the decision made in a later month.
    assignment: String,
    /// Whether the traces are recorded.
    on: bool,
}

/// The days of one payer in a month of action.
struct MonthDays {
    action: Period,
    from: NaiveDate,
    to: NaiveDate,
}

impl MonthDays {
    fn count(&self) -> i64 {
        i64::from(calendar_days(self.from, self.to))
    }

    fn count_t(&self, c: &mut Calc) -> Val {
        c.days("days", self.count(), || {
            Source::calendar(self.from, self.to)
        })
    }
}

/// The pay of one payer for a month of action.
struct MonthPay {
    value: Val,
    /// The daily base the row shows.
    base: Amount,
}

impl PaidLeave<'_> {
    fn rows(&self) -> Vec<(AccrualRow, RowTraces)> {
        let mut out = Vec::new();
        let mut employer_by_month: BTreeMap<Period, Amount> = BTreeMap::new();
        for (kind, from, to) in self.parts() {
            let months = split_by_month(from, to);
            let ranges: Vec<(NaiveDate, NaiveDate)> =
                months.iter().map(|(_, f, t)| (*f, *t)).collect();
            for (i, (action, from, to)) in months.into_iter().enumerate() {
                let month = MonthDays { action, from, to };
                let mut c = calc_of(self.on);
                let pay = if kind == self.payers.pfu {
                    // With no employer's days in the month, the Pension Fund's days take the whole
                    // cap.
                    // saturate: no employer's pay in the month is a pay of zero
                    let employer = employer_by_month.get(&action).copied().unwrap_or_default();
                    self.fund_pay(&mut c, &ranges, i, &month, employer)
                } else {
                    let pay = self.employer_pay(&mut c, &ranges, i, &month);
                    *employer_by_month.entry(action).or_default() += pay.value.amount();
                    pay
                };
                self.explain_payer(&mut c, kind);
                out.push((self.row(kind, &month, &pay), self.traces(c, &month, &pay)));
            }
        }
        out
    }

    /// The days of each payer: the employer's first days, then those of the Pension Fund.
    fn parts(&self) -> Vec<(Id, NaiveDate, NaiveDate)> {
        let mut out = Vec::new();
        let pfu_from = self.pfu_from();
        if self.employer_days > 0 {
            out.push((
                self.payers.employer,
                self.leave.from,
                pfu_from - Days::new(1),
            ));
        }
        if pfu_from <= self.paid_to {
            out.push((self.payers.pfu, pfu_from, self.paid_to));
        }
        out
    }

    fn pfu_from(&self) -> NaiveDate {
        if self.employer_days > 0 {
            let employer_to = dates::add_days(self.leave.from, self.employer_days - 1);
            employer_to.min(self.paid_to) + Days::new(1)
        } else {
            self.leave.from
        }
    }

    /// The share of the month `i` of `ranges`, from the unrounded daily average of Порядок № 1266:
    /// one product for all the paid days of the payer, the last month the rest.
    fn month_part(
        &self,
        c: &mut Calc,
        ranges: &[(NaiveDate, NaiveDate)],
        i: usize,
        month: &MonthDays,
    ) -> (Val, Val) {
        let days = month.count_t(c);
        let percent = c.percent("percent", self.percent.value(), || self.percent_src.clone());
        let v = month_part_t(c, &self.avg, ranges, i, &days, &percent);
        (v, days)
    }

    /// The employer's first days are not limited.
    fn employer_pay(
        &self,
        c: &mut Calc,
        ranges: &[(NaiveDate, NaiveDate)],
        i: usize,
        month: &MonthDays,
    ) -> MonthPay {
        let (value, _) = self.month_part(c, ranges, i, month);
        MonthPay {
            value,
            base: self.avg.daily,
        }
    }

    /// For a specialist of a Дія Сіті resident, the benefit for the Pension Fund's days does not
    /// exceed the salary on which ESV was paid (ст. 17 ч. 3 Закону № 1105-XIV; Порядок № 1266, п. 2
    /// абз. 4): the cap × the days of the Pension Fund of the month. Then the monthly cap applies to
    /// what the `employer`'s days of the month leave of it.
    fn fund_pay(
        &self,
        c: &mut Calc,
        ranges: &[(NaiveDate, NaiveDate)],
        i: usize,
        month: &MonthDays,
        employer: Amount,
    ) -> MonthPay {
        let (value, days) = self.month_part(c, ranges, i, month);
        let uncapped = value.amount();
        let value = self.avg.diia_capped_t(c, value, &days);
        let before_month = value.amount();
        // The paid days cover the whole calendar month, as the sick leave computes it (the days
        // after the limit of a care or of the year are paid by no one).
        let whole =
            self.leave.from <= month.action.first_day() && self.paid_to >= month.action.last_day();
        let value = match &self.month_cap {
            Some(cap) if whole => cap.apply_rest_t(c, &value, employer),
            Some(_) | None => value,
        };

        // A capped row shows the daily cap, so its amount agrees with `base` × days. A row that the
        // monthly cap reduced shows its daily share to the kopeck (the row keeps its amount: `topup`
        // recomputes a row based on an average only when they disagree).
        let amount = value.amount();
        let base = match &self.avg.diia_cap {
            _ if amount < before_month => daily_share(amount, month.count(), self.percent),
            Some(cap) if amount < uncapped => Amount::new(cap.value()),
            Some(_) | None => self.avg.daily,
        };
        MonthPay { value, base }
    }

    /// Notes who pays the days and which of them nobody pays.
    fn explain_payer(&self, c: &mut Calc, kind: Id) {
        let cause = cause_label(&self.leave.cause);
        if kind == self.payers.employer {
            c.note(|| {
                Reason::new(r::SICK_EMPLOYER_DAYS)
                    .param("days", Value::days(self.employer_days))
                    .param("cause", Value::text(cause))
            });
            return;
        }
        if self.employer_days > 0 {
            let days = i64::from(calendar_days(self.pfu_from(), self.paid_to));
            c.note(|| Reason::new(r::SICK_FUND_DAYS).param("days", Value::days(days)));
        } else {
            c.note(|| fund_first_day_reason(self.first_days_used, cause));
        }
        if self.paid_to < self.leave.to {
            c.note(|| {
                care_days_limit_reason(
                    i64::from(calendar_days(self.leave.from, self.paid_to)),
                    cause,
                    i64::from(calendar_days(self.paid_to + Days::new(1), self.leave.to)),
                )
            });
        }
    }

    fn row(&self, kind: Id, month: &MonthDays, pay: &MonthPay) -> AccrualRow {
        let mut row = AccrualRow::new(
            self.emp.reference(),
            Ref::new(kind),
            month.action,
            pay.value.amount(),
        );
        row.from = Some(month.from);
        row.to = Some(month.to);
        row.days = month.count();
        row.base = Some(pay.base);
        row.percent = Some(self.percent);
        row.source = Some(self.leave.doc);
        row.note = format!(
            "Лікарняний {} ({}–{}), {}%: {}{}",
            self.leave.number,
            module_sdk_ledger::kernel::format_date_ua(self.leave.from),
            module_sdk_ledger::kernel::format_date_ua(self.leave.to),
            self.percent.value().normalize(),
            self.avg.explain(),
            self.assignment,
        );
        row
    }

    fn traces(&self, c: Calc, month: &MonthDays, pay: &MonthPay) -> RowTraces {
        let mut out: RowTraces = c
            .finish(rule::SICK_PAY, &pay.value)
            .map(|t| ("amount", t))
            .into_iter()
            .collect();
        if self.on {
            out.extend(self.avg.shown_trace().map(|t| ("base", t)));
            let mut c = Calc::on();
            let days = month.count_t(&mut c);
            out.extend(c.finish(rule::SICK_PAY, &days).map(|t| ("days", t)));
            let mut c = Calc::on();
            let percent = c.percent("percent", self.percent.value(), self.percent_src.clone());
            out.extend(c.finish(rule::SICK_PAY, &percent).map(|t| ("percent", t)));
        }
        out
    }
}
