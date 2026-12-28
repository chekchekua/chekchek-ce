//! The amounts of a leave of a lighter work ([`crate::payroll::calc::lighter_work`]) in the document:
//! the table of the months and the sum at the expense of the Pension Fund.

use chrono::NaiveDate;
use module_sdk_ledger::explain::{Explain, Subject};
use module_sdk_ledger::kernel::Days as DayCount;
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::kernel::trace::{Calc, Reason, Source, Unit, Val};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, TypedRow};
use rust_decimal_macros::dec;

use super::{
    LighterWorkLine, SickCause, SickLeaveHeader, SickLeaveTables, SickLeaveTotals, cause_code,
    load_employee_opt,
};
use crate::hr::Employee;
use crate::payroll::calc::average::{MonthCap, PaidAverage, benefit_month_cap};
use crate::payroll::calc::lighter_work::{self, LighterPart};
use crate::payroll::calc::sick::sick_terms_of;
use crate::payroll::domain::rules::average::avg_reasons as r;
use crate::payroll::explain::average as rule;
use crate::payroll::model::norms::SICK_LIGHTER_WORK_MONTHS;

/// Whether the leave is of a lighter work.
pub(super) fn is_lighter(doc: &Document) -> Result<bool> {
    Ok(cause_code(doc)? == SickCause::LighterWork.code())
}

/// The calculation of the months: how much is paid, by what percent.
pub(super) struct LighterPay<'a> {
    pub avg: &'a PaidAverage,
    pub percent: Percent,
    pub source: Option<&'a Source>,
    /// The paid days of the leave.
    pub paid: (NaiveDate, NaiveDate),
}

impl LighterPay<'_> {
    /// Fills the table of the months, the days and the sum of the Fund. A month whose wages are not
    /// accrued yet counts them as zero; [`check`] refuses the posting.
    pub(super) fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &mut Document,
        emp: &Employee,
    ) -> Result<()> {
        let parts = lighter_work::parts(ctx, doc, emp, self.paid)?;
        let cap = benefit_month_cap(ctx, self.paid.0)?;
        let ex = ctx.explain();
        let (mut total, mut lines, mut values) = (ex.calc(), Vec::new(), Vec::new());
        for (i, part) in parts.iter().enumerate() {
            let mut c = ex.calc();
            let (line, v) = self.month_t(&mut c, part, cap.as_ref());
            let table = SickLeaveTables::F.lighter_work.name();
            ex.put(
                || Subject::cell(table, i, LighterWorkLine::F.amount.name()),
                c.finish(rule::SICK_PAY, &v),
            );
            self.put_cells(ex, i, part);
            values.push(total.amount("lighterMonth", line.amount, Source::Input));
            lines.push(line);
        }
        let sum = super::pay::sum_t(&mut total, &values);
        let sum = total.because(sum, || Reason::new(r::SICK_LIGHTER_WORK_FUND));

        let f = SickLeaveHeader::F;
        let days: i64 = lines.iter().map(|l| l.days).sum();
        let all = doc.header.read_req(f.total_days)?.get();
        doc.header.write(f.pfu_days, DayCount::new(days));
        doc.header
            .write(f.benefit_unpaid_days, DayCount::new((all - days).max(0)));
        doc.header.write(f.employer_amount, Amount::ZERO);
        doc.header.write(f.pfu_amount, sum.amount());
        doc.totals.write(SickLeaveTotals::F.total, sum.amount());
        doc.tables.insert(
            SickLeaveTables::F.lighter_work.name().to_string(),
            lines
                .iter()
                .map(|l| {
                    let mut row = Row::new();
                    l.write(&mut row);
                    row
                })
                .collect(),
        );
        ex.put(
            || Subject::field(f.pfu_amount.name()),
            total.finish(rule::SICK_PAY, &sum),
        );
        if all > days {
            let mut c = ex.calc();
            let leave = c.days("leaveDays", all, || Source::field(f.total_days.name()));
            let paid = c.days("paidDays", days, || {
                Source::calendar(self.paid.0, self.paid.1)
            });
            let unpaid = c.sub(&leave, &paid);
            ex.put(
                || Subject::field(f.benefit_unpaid_days.name()),
                c.finish(rule::SICK_PAY, &unpaid),
            );
        }
        Ok(())
    }

    /// The explanations of the cells of a month besides its benefit.
    fn put_cells(&self, ex: Explain<'_>, i: usize, part: &LighterPart) {
        let f = LighterWorkLine::F;
        let cell = |field: &'static str, make: &dyn Fn(&mut Calc) -> Val| {
            let mut c = ex.calc();
            let v = make(&mut c);
            ex.put(
                || Subject::cell(SickLeaveTables::F.lighter_work.name(), i, field),
                c.finish(rule::SICK_PAY, &v),
            );
        };
        cell(f.days.name(), &|c| days_t(c, part));
        cell(f.benefit_by_rules.name(), &|c| {
            let days = days_t(c, part);
            self.general_t(c, &days)
        });
        cell(f.wages.name(), &|c| wages_t(c, part));
        cell(f.benefit_max.name(), &|c| {
            let days = days_t(c, part);
            self.limit_t(c, part, &days)
        });
    }

    /// The benefit by the general rules: average × percent × days.
    fn general_t(&self, c: &mut Calc, days: &Val) -> Val {
        let percent = match self.source {
            Some(s) => c.percent("percent", self.percent.value(), || s.clone()),
            None => c.operand(
                "percent",
                self.percent.value(),
                Unit::Percent,
                Source::Constant,
            ),
        };
        let general = self.avg.pay_t(c, days, &percent);
        self.avg.diia_capped_t(c, general, days)
    }

    /// What the wages for the lighter work leave of the previous wages, at least zero.
    fn limit_t(&self, c: &mut Calc, part: &LighterPart, days: &Val) -> Val {
        let whole = c.constant("wholePercent", dec!(100), Unit::Percent);
        let before = self.avg.pay_t(c, days, &whole);
        let w = wages_t(c, part);
        let left = c.sub(&before, &w);
        let zero = c.constant("nothing", dec!(0), Unit::Money);
        c.max(&left, &zero)
    }

    /// `max(0; min(average × percent × days; average × days − wages))`, not over the monthly cap of
    /// ч. 3 ст. 17 Закону № 1105-XIV. The percent applies before the limit («обчислюється за
    /// загальними правилами, але надається в розмірі, який …»).
    fn month_t(
        &self,
        c: &mut Calc,
        part: &LighterPart,
        cap: Option<&MonthCap>,
    ) -> (LighterWorkLine, Val) {
        let days = days_t(c, part);
        let general = self.general_t(c, &days);
        let limit = self.limit_t(c, part, &days);
        let v = c.min(&general, &limit);
        let v = if general.decimal() > limit.decimal() {
            c.because(v, || Reason::new(r::SICK_LIGHTER_WORK_LIMIT))
        } else {
            v
        };
        let v = match cap {
            Some(cap)
                if part.from == part.month.first_day() && part.to == part.month.last_day() =>
            {
                cap.apply_rest_t(c, &v, Amount::ZERO)
            }
            Some(_) | None => v,
        };
        let line = LighterWorkLine {
            month: part.month,
            from: part.from,
            to: part.to,
            days: part.days,
            benefit_by_rules: general.amount(),
            wages: wages_of(part),
            benefit_max: limit.amount(),
            amount: v.amount(),
        };
        (line, v)
    }
}

fn days_t(c: &mut Calc, part: &LighterPart) -> Val {
    c.days("days", part.days, || Source::calendar(part.from, part.to))
}

/// The wages of the month for the lighter work. Those not accrued yet are unknown: a draft shows the
/// benefit without them, and [`check`] refuses its posting.
fn wages_of(part: &LighterPart) -> Amount {
    match part.wages {
        Some(wages) => wages,
        None => Amount::ZERO,
    }
}

fn wages_t(c: &mut Calc, part: &LighterPart) -> Val {
    c.amount("lighterWages", wages_of(part), Source::Input)
}

/// A leave of a lighter work is not posted while the wages of a paid month are not accrued (the limit
/// of ч. 8 ст. 15 Закону № 1105-XIV is unknown), or when they are not those the table was filled by.
pub(super) fn check(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = SickLeaveHeader::F;
    if !is_lighter(doc)? {
        return Ok(());
    }
    let (Some(emp), Some(start), Some(end)) = (
        load_employee_opt(ctx, doc)?,
        doc.header.read(f.start_date)?,
        doc.header.read(f.end_date)?,
    ) else {
        return Ok(());
    };
    if end < start {
        return Ok(());
    }

    let terms = sick_terms_of(ctx, doc, &emp, ((start, end), &cause_code(doc)?))?;
    if SICK_LIGHTER_WORK_MONTHS
        .on(ctx, terms.case.start)?
        .is_none()
    {
        errors.push(f.cause.error(
            "Допомогу за легшу роботу програма рахує для випадків з 01.01.2023: за раніший внесіть суму в «Нарахування зарплати»",
        ));
        return Ok(());
    }
    let Some(paid_to) = terms.paid_to else {
        return Ok(());
    };

    let lines = doc.rows(SickLeaveTables::F.lighter_work.name());
    for (i, part) in lighter_work::parts(ctx, doc, &emp, (start, paid_to))?
        .into_iter()
        .enumerate()
    {
        let month = part.month.label_ua();
        let Some(wages) = part.wages else {
            errors.push(f.end_date.error(format!(
                "Спершу нарахуйте зарплату за {month}: допомога за легшу роботу разом із нею не може перевищувати попередньої зарплати (ч. 8 ст. 15 Закону № 1105-XIV)"
            )));
            continue;
        };
        let filled = match lines.get(i) {
            Some(l) => l.read(LighterWorkLine::F.wages)?,
            None => None,
        };
        if filled.is_some_and(|w| w != wages) {
            errors.push(f.pfu_amount.error(format!(
                "Зарплата за легшу роботу за {month} змінилася: перерахуйте листок"
            )));
        }
    }
    Ok(())
}
