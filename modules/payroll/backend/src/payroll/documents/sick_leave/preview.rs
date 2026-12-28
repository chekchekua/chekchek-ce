//! The fill calculation of the sick leave ([`preview_warned`]): the percent, the paid days of each
//! payer ([`PaidDays`]), the amounts with their explanations ([`Benefit`]).

use chrono::{Days, NaiveDate};
use module_sdk_ledger::explain::{Explain, Subject};
use module_sdk_ledger::kernel::Days as DayCount;
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kernel::trace::{Calc, Reason, Source, Val, Value};
use module_sdk_ledger::meta::derived;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::FieldValue;
use module_sdk_ledger::typed::TypedRow;

use super::pay::{SickPay, diia_min_wage_warning, sum_t};
use super::{
    Based, IsolationPay, SickLeaveHeader, SickLeaveTotals, base_warnings, cause_code, cause_label,
    full_by_cause, full_pay, isolation_pay, lighter, refusal, under_a_month_text,
};
use crate::hr::{
    Employee, Preview, calendar_days, load_employee_opt, preview_inputs, split_by_month,
};
use crate::payroll::calc::average::{
    AverageResult, PaidAverage, benefit_month_cap, pfu_daily_rounded,
};
use crate::payroll::calc::sick::{
    SickCase, SickTerms, care_days_limit_reason, fund_first_day_reason, sick_terms_of,
};
use crate::payroll::domain::rules::average::avg_reasons as r;
use crate::payroll::explain::average as rule;
use crate::payroll::model::catalogs::accrual_kind::SickPercent;

/// The fill calculation, with the warnings about the sum at the expense of the Pension Fund (the
/// reasons with tone «warning» in its explanation:
/// [`crate::payroll::calc::average::pfu_daily_rounded`], [`diia_min_wage_warning`]) and with what
/// the calculation stamp keeps of its average ([`Based`]).
pub(super) fn preview_warned(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
) -> Result<Option<(Preview, Vec<Reason>, Based)>> {
    let f = SickLeaveHeader::F;
    let (Ok(Some(start)), Ok(Some(end))) =
        (doc.header.read(f.start_date), doc.header.read(f.end_date))
    else {
        return Ok(None);
    };
    if end < start {
        return Ok(None);
    }
    let Some(emp) = load_employee_opt(ctx, doc)? else {
        return Ok(None);
    };
    let cause = cause_code(doc)?;
    let percent = PayPercent::of(ctx, doc, &emp, start, &cause)?;

    // A continuation belongs to the case of its primary leave: it uses the base period of the case
    // (Порядок № 1266, п. 25) and the employer's first days of the case minus those the leaves
    // before it had (абз. 2 ч. 2 ст. 15 Закону № 1105-XIV). Under ч. 3, 4 ст. 15 Закону № 1105-XIV
    // care is paid for at most the days set by law, and a continuation gets the rest of them. Until
    // 2023, seasonal or temporary work had the limit of 75 days a year (`calc::sick::sick_terms`).
    let terms = sick_terms_of(ctx, doc, &emp, ((start, end), &cause))?;
    let (hired, result, based) = average_of_case(ctx, doc, &emp, &terms.case)?;
    if let Some(hired) = hired {
        write_no_benefit(doc);
        let note = under_a_month_text(ctx, hired, terms.case.start, doc.date, false)?;
        let preview = Preview {
            daily: Amount::ZERO,
            note,
        };
        return Ok(Some((preview, Vec::new(), based)));
    }

    let avg = result.preliminary();
    let ex = ctx.explain();
    let preview = Preview {
        daily: avg.daily,
        note: avg.explain(),
    };
    let days = PaidDays::of((start, end), &terms);
    days.write(doc);
    // No percent — no sums: the days and the average are known ([`super::percent_missing`] refuses
    // the posting); any percent of no earnings is nothing.
    let paid_percent = match percent.value {
        Some(p) => p,
        None if avg.daily.is_zero() => Percent::ZERO,
        None => {
            doc.totals.write(SickLeaveTotals::F.total, Amount::ZERO);
            put_average(ex, &avg);
            return Ok(Some((preview, Vec::new(), based)));
        }
    };

    let source = percent.source.as_ref();
    if lighter::is_lighter(doc)? {
        if terms.paid_to.is_some() {
            let pay = lighter::LighterPay {
                avg: &avg,
                percent: paid_percent,
                source,
                paid: (start, days.paid_to),
            };
            pay.fill(ctx, doc, &emp)?;
        } else {
            doc.totals.write(SickLeaveTotals::F.total, Amount::ZERO);
        }
        put_average(ex, &avg);
        return Ok(Some((preview, Vec::new(), based)));
    }
    let mut benefit = Benefit::of(ctx, &avg, &days, (paid_percent, source), &cause)?;
    let warnings = benefit.warnings(ctx, doc, &emp, terms.case.start)?;
    for w in &warnings {
        let w = w.clone();
        benefit.fund_calc.note(move || w);
    }
    benefit.write(doc);
    benefit.put(ex);
    put_average(ex, &avg);
    Ok(Some((preview, warnings, based)))
}

/// The percent of the average paid and where it comes from.
struct PayPercent {
    value: Option<Percent>,
    source: Option<Source>,
}

impl PayPercent {
    fn of(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &mut Document,
        emp: &Employee,
        start: NaiveDate,
        cause: &str,
    ) -> Result<Self> {
        let f = SickLeaveHeader::F;
        // Self-isolation is paid at the percentage set by law regardless of the tenure (ч. 2 ст. 17
        // Закону № 1105-XIV), so the percentage by tenure is not asked for.
        let profession = doc.header.read(f.isolation_profession)?;
        if let IsolationPay::Percent {
            percent, source, ..
        } = isolation_pay(ctx, Some(emp), start, cause, profession)?
        {
            return Ok(PayPercent {
                value: Some(percent),
                source: Some(source),
            });
        }

        // The percentage by tenure is derived ([`super::derive_percent`]). The cases of
        // [`full_by_cause`] get 100 % regardless of the tenure, which also overrides a percentage
        // chosen by hand before the cause or the flag was set.
        if full_by_cause(doc)?
            && derived::is_kept(&doc.header, f.percent.name())
            && doc.header.read(f.percent)? != Some(SickPercent::Full)
        {
            let full = FieldValue::write_value(&SickPercent::Full);
            derived::set_taken_value(&mut doc.header, f.percent.name(), full);
        }
        let value = match doc.header.read(f.percent)? {
            Some(p) => Some(p.pay_percent(ctx, start)?.into()),
            None if full_pay::full_pay(ctx, emp, start)? => {
                Some(SickPercent::Full.pay_percent(ctx, start)?.into())
            }
            None => None,
        };
        Ok(PayPercent {
            value,
            source: (!doc.header.blank_at(f.percent)).then(|| Source::field(f.percent.name())),
        })
    }
}

/// Reads the history once: whether the employee had been employed for less than a calendar month
/// before the insured case, and the average of the base period of the case with the gaps in its
/// base. These give the warnings of the document and its refusal to post. The same pass takes the
/// fingerprint of the base (the calculation stamp).
fn average_of_case(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    emp: &Employee,
    case: &SickCase,
) -> Result<(Option<NaiveDate>, AverageResult, Based)> {
    let short_tenure = doc
        .header
        .read(SickLeaveHeader::F.short_tenure)?
        .is_some_and(|b| b);
    preview_inputs(ctx, doc, emp, |i| {
        let result = case.average(ctx, i, short_tenure)?;
        let hired = case.hired_under_a_month(i.timeline);
        let based = Based {
            prints: i.base_print(result.average())?.into_iter().collect(),
            warnings: base_warnings(&result),
            refusal: refusal(ctx, &result, hired, doc.date)?,
        };
        Ok((hired, result, based))
    })
}

/// With less than a calendar month of employment (п. 27) no benefit is assigned: the sums are zero,
/// the absence is kept (the days are not paid as salary), and the warning says where to enter the
/// sum determined outside the program.
fn write_no_benefit(doc: &mut Document) {
    let f = SickLeaveHeader::F;
    doc.header.write(f.avg_daily, Amount::ZERO);
    doc.header.write(f.employer_amount, Amount::ZERO);
    doc.header.write(f.pfu_amount, Amount::ZERO);
    doc.totals.write(SickLeaveTotals::F.total, Amount::ZERO);
}

fn put_average(ex: Explain<'_>, avg: &PaidAverage) {
    if ex.is_on() {
        ex.put(
            || Subject::field(SickLeaveHeader::F.avg_daily.name()),
            avg.shown_trace(),
        );
    }
}

/// The days of the leave by payer.
struct PaidDays {
    start: NaiveDate,
    end: NaiveDate,
    total: i64,
    paid: i64,
    /// If no day is paid, the paid period is empty: it ends before the start.
    paid_to: NaiveDate,
    employer: i64,
    pfu: i64,
    first_days_used: bool,
    year_limited: bool,
}

/// The days of one payer in a month: the month, the first and the last of them.
type MonthDays = (Period, NaiveDate, NaiveDate);

impl PaidDays {
    fn of((start, end): (NaiveDate, NaiveDate), terms: &SickTerms) -> Self {
        let (paid, paid_to) = match terms.paid_to {
            Some(to) => (i64::from(calendar_days(start, to)), to),
            None => (0, start - Days::new(1)),
        };
        let employer = paid.min(terms.employer_days);
        PaidDays {
            start,
            end,
            total: i64::from(calendar_days(start, end)),
            paid,
            paid_to,
            employer,
            pfu: paid - employer,
            first_days_used: terms.first_days_used,
            year_limited: terms.year_limited,
        }
    }

    fn unpaid(&self) -> i64 {
        self.total - self.paid
    }

    fn write(&self, doc: &mut Document) {
        let f = SickLeaveHeader::F;
        let h = &mut doc.header;
        h.write(f.total_days, DayCount::new(self.total));
        h.write(f.employer_days, DayCount::new(self.employer));
        h.write(f.pfu_days, DayCount::new(self.pfu));
        h.write(f.benefit_unpaid_days, DayCount::new(self.unpaid()));
        h.write(f.seasonal_year_limit, self.year_limited);
    }

    /// Splits the paid days of each payer (the employer, the Pension Fund) by month. A part without
    /// days pays nothing and is left out; nobody pays the days after `paid_to`.
    fn by_month(&self) -> (Vec<MonthDays>, Vec<MonthDays>) {
        let employer_to = dates::add_days(self.start, self.employer.max(1) - 1);
        let (mut employer, mut pfu) = (Vec::new(), Vec::new());
        for (month, from, to) in split_by_month(self.start, self.paid_to) {
            if self.employer == 0 || from > employer_to {
                pfu.push((month, from, to));
                continue;
            }
            employer.push((month, from, to.min(employer_to)));
            if to > employer_to {
                pfu.push((month, employer_to + Days::new(1), to));
            }
        }
        (employer, pfu)
    }
}

/// The amounts of the leave with their traces (rule `payroll.sick_pay`). Each month part is
/// `average × days × percent / 100`, rounded once.
struct Benefit<'a> {
    avg: &'a PaidAverage,
    days: &'a PaidDays,
    percent: Percent,
    percent_src: Option<&'a Source>,
    /// Under ч. 3 ст. 17 Закону № 1105-XIV the benefit «в розрахунку на місяць» does not exceed the
    /// maximum ESV base.
    month_cap: Option<crate::payroll::calc::average::MonthCap>,
    pfu_months: Vec<MonthDays>,
    employer_by_month: Vec<(Period, Amount)>,
    /// The label of the cause of the leave.
    cause: &'static str,
    employer_calc: Calc,
    fund_calc: Calc,
    employer: Val,
    fund: Val,
    fund_capped: bool,
    /// The part of the Pension Fund benefit that the monthly cap cut only because the employer's
    /// days count towards it: what the cap alone would leave and what it leaves, by month.
    employer_cut: Vec<(Amount, Amount)>,
}

impl<'a> Benefit<'a> {
    fn of(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        avg: &'a PaidAverage,
        days: &'a PaidDays,
        (percent, percent_src): (Percent, Option<&'a Source>),
        cause: &str,
    ) -> Result<Self> {
        let ex = ctx.explain();
        let (mut employer_calc, mut fund_calc) = (ex.calc(), ex.calc());
        let (employer_months, pfu_months) = days.by_month();
        let month_cap = benefit_month_cap(ctx, days.start)?;
        let pay = SickPay {
            percent,
            percent_src,
            month_cap: month_cap.as_ref(),
            paid: (days.start, days.paid_to),
        };

        let employer_parts = pay.employer_parts_t(&mut employer_calc, avg, &employer_months);
        let employer_by_month: Vec<(Period, Amount)> = employer_months
            .iter()
            .zip(&employer_parts)
            .map(|((month, _, _), v)| (*month, v.amount()))
            .collect();
        let fund = pay.pfu_parts_t(&mut fund_calc, avg, &pfu_months, &employer_by_month);

        let employer = sum_t(&mut employer_calc, &employer_parts);
        let fund_total = sum_t(&mut fund_calc, &fund.parts);
        let mut out = Benefit {
            avg,
            days,
            percent,
            percent_src,
            month_cap,
            pfu_months,
            employer_by_month,
            cause: cause_label(cause),
            employer_calc,
            fund_calc,
            employer,
            fund: fund_total,
            fund_capped: fund.capped,
            employer_cut: fund.employer_cut,
        };
        out.explain_payers();
        Ok(out)
    }

    fn explain_payers(&mut self) {
        let (days, cause) = (self.days, self.cause);
        let from_first_day = || fund_first_day_reason(days.first_days_used, cause);
        if days.employer > 0 {
            let employer = self.employer_calc.because(self.employer.clone(), || {
                Reason::new(r::SICK_EMPLOYER_DAYS)
                    .param("days", Value::days(days.employer))
                    .param("cause", Value::text(cause))
            });
            self.employer = employer;
            self.fund_calc
                .note(|| Reason::new(r::SICK_FUND_DAYS).param("days", Value::days(days.pfu)));
        } else {
            self.employer_calc.note(from_first_day);
            self.fund_calc.note(from_first_day);
        }
        if days.unpaid() > 0 {
            self.fund_calc
                .note(|| care_days_limit_reason(days.paid, cause, days.unpaid()));
        }
    }

    fn sick_pay(&self) -> SickPay<'_> {
        SickPay {
            percent: self.percent,
            percent_src: self.percent_src,
            month_cap: self.month_cap.as_ref(),
            paid: (self.days.start, self.days.paid_to),
        }
    }

    /// Collects the warnings about the sum of the заява-розрахунок. They appear in the explanation
    /// of `pfuAmount`, the warnings of the document, the print form and «Дані для заяви-розрахунку
    /// до ПФУ».
    fn warnings(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        emp: &Employee,
        case_start: NaiveDate,
    ) -> Result<Vec<Reason>> {
        let mut out = Vec::new();
        if !self.fund_capped {
            // Not for a part that a cap reduced: the cap has its own warning
            // (`SICK_DIIA_CAP_SHARE_ROUNDED`).
            out.extend(pfu_daily_rounded(
                self.avg.day_rate(),
                self.avg.daily,
                self.percent,
                self.days.pfu,
                self.fund.amount(),
            ));
        }
        let short_tenure = doc
            .header
            .read(SickLeaveHeader::F.short_tenure)?
            .is_some_and(|b| b);
        let pay = self.sick_pay();
        out.extend(diia_min_wage_warning(
            self.avg,
            self.fund.amount(),
            || {
                preview_inputs(ctx, doc, emp, |i| {
                    i.order_1266_diia_accrued(ctx, case_start, short_tenure)
                        .map(AverageResult::preliminary)
                })
            },
            |c, alt| {
                pay.pfu_parts_t(c, alt, &self.pfu_months, &self.employer_by_month)
                    .parts
            },
        )?);
        Ok(out)
    }

    fn write(&self, doc: &mut Document) {
        let f = SickLeaveHeader::F;
        let cut: Amount = self.employer_cut.iter().map(|(w, a)| *w - *a).sum();
        if cut.is_positive() {
            doc.header.write(f.month_cap_employer_cut, cut);
        } else {
            doc.header.unset(f.month_cap_employer_cut);
        }
        let (employer, fund) = (self.employer.amount(), self.fund.amount());
        doc.header.write(f.employer_amount, employer);
        doc.header.write(f.pfu_amount, fund);
        doc.totals.write(SickLeaveTotals::F.total, employer + fund);
    }

    /// Records the explanations of «Днів без оплати», of the cut by the monthly cap and of the
    /// amounts of both payers.
    fn put(self, ex: Explain<'_>) {
        let f = SickLeaveHeader::F;
        let days = self.days;
        if days.unpaid() > 0 {
            let mut c = ex.calc();
            let all = c.days("leaveDays", days.total, || {
                Source::calendar(days.start, days.end)
            });
            let paid = c.days("paidDays", days.paid, || {
                Source::calendar(days.start, days.paid_to)
            });
            let unpaid = c.sub(&all, &paid);
            let unpaid = c.because(unpaid, || {
                care_days_limit_reason(days.paid, self.cause, days.unpaid())
            });
            ex.put(
                || Subject::field(f.benefit_unpaid_days.name()),
                c.finish(rule::SICK_PAY, &unpaid),
            );
        }
        if !self.employer_cut.is_empty() {
            let mut c = ex.calc();
            let parts: Vec<Val> = self
                .employer_cut
                .iter()
                .map(|(within, after)| {
                    let w = c.amount("fundWithinCap", *within, Source::Input);
                    let a = c.amount("fundAfterCap", *after, Source::Input);
                    c.sub(&w, &a)
                })
                .collect();
            let cut = sum_t(&mut c, &parts);
            ex.put(
                || Subject::field(f.month_cap_employer_cut.name()),
                c.finish(rule::SICK_PAY, &cut),
            );
        }
        ex.put(
            || Subject::field(f.employer_amount.name()),
            self.employer_calc.finish(rule::SICK_PAY, &self.employer),
        );
        ex.put(
            || Subject::field(f.pfu_amount.name()),
            self.fund_calc.finish(rule::SICK_PAY, &self.fund),
        );
    }
}
