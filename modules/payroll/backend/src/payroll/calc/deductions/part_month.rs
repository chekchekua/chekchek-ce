//! A provisional decision: how to treat alimony as a fixed sum (ст. 184 СК) and the guaranteed
//! minimum of alimony (ст. 182 ч. 2 абз. 2 СК) in a month the order is in force for only part of,
//! with «Утримувати з» or «Утримувати по» in the middle of the month. The obligation runs from the
//! day of the claim (ст. 191 ч. 1 СК); no norm says how to count a part of a month. The rule: the
//! monthly sum × the calendar days in force ÷ the calendar days of the month, rounded to the kopeck
//! once: 3 000,00 × 16 / 31 = 1 548,39 from 16.10. The fixed monthly part of a debt is not split:
//! it is a pace of paying a debt, not a deduction for a time.
//!
//! This is the only place of the rule ([`PART_MONTH`]): the other variant is a change of the
//! constant.

use module_sdk_ledger::kernel::Period;
use module_sdk_ledger::kernel::trace::{Calc, Reason, Source, Unit, Val};

use super::DeductionOrder;
use crate::payroll::domain::rules::deductions::deduction_reasons as r;

/// How a monthly sum of alimony is withheld in a month the order is in force only part of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartMonth {
    /// (а) by the calendar days in force — the accepted method.
    CalendarDays,
    /// (б) the whole monthly sum.
    Whole,
}

/// Variant (а): by the calendar days in force.
pub const PART_MONTH: PartMonth = PartMonth::CalendarDays;

/// The calendar days of `p` on which the order is in force (both dates included) and the days of
/// the month; `None` if it is in force the whole month (or under [`PartMonth::Whole`]).
pub fn days_in_force(o: &DeductionOrder, p: Period) -> Option<(i64, i64)> {
    if PART_MONTH == PartMonth::Whole {
        return None;
    }
    let (first, last) = (p.first_day(), p.last_day());
    let from = o.from.max(first);
    let to = match o.to {
        Some(t) => t.min(last),
        None => last,
    };
    let month = (last - first).num_days() + 1;
    let days = ((to - from).num_days() + 1).clamp(0, month);
    (days < month).then_some((days, month))
}

/// The monthly sum for the days in force, in a trace: `sum × daysInForce ÷ monthDays`, rounded to the kopeck once, with the
/// reason `ALIMONY_PART_MONTH`; `sum` itself when the order is in force the whole month.
pub fn part_t(c: &mut Calc, sum: Val, o: &DeductionOrder, p: Period) -> Val {
    let Some((days, month)) = days_in_force(o, p) else {
        return sum;
    };
    let d = c.days("daysInForce", days, || o.source_doc());
    let m = c.days("monthDays", month, Source::Constant);
    let v = c.mul(&sum, &d);
    let v = match c.div(&v, &m) {
        Some(v) => v,
        // a month has days
        None => return sum,
    };
    let v = c.money(&v);
    let v = c.as_unit(v, Unit::Money);
    c.because(v, || {
        Reason::new(r::ALIMONY_PART_MONTH)
            .param("daysInForce", &d)
            .param("monthDays", &m)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use module_sdk_ledger::kernel::Amount;

    fn order(from: (u32, u32), to: Option<(u32, u32)>) -> DeductionOrder {
        let d = |(m, day): (u32, u32)| NaiveDate::from_ymd_opt(2026, m, day).unwrap();
        DeductionOrder {
            id: module_sdk_ledger::kernel::Id::new(),
            number: "УТ-000001".into(),
            date: d(from),
            version: 1,
            employee: module_sdk_ledger::kernel::Id::new(),
            kind: crate::payroll::documents::deduction_order::DeductionKind::AlimonyFixed,
            method: crate::payroll::documents::deduction_order::DeductionMethod::Fixed,
            recipient: None,
            contract: None,
            from: d(from),
            to: to.map(d),
            share: None,
            percent: None,
            amount: Amount::from_int(3000),
            debt_total: Amount::ZERO,
            min_guaranteed: false,
            children: Vec::new(),
            notified_on: None,
            executor_debts: Vec::new(),
        }
    }

    /// The amount of [`part_t`].
    fn part_of(amount: Amount, o: &DeductionOrder, p: Period) -> Amount {
        let mut c = Calc::off();
        let sum = c.amount("amount", amount, Source::Input);
        part_t(&mut c, sum, o, p).amount()
    }

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    /// The percent of a posted order is required; without one the calculation stops, it does not
    /// withhold zero.
    #[test]
    fn an_order_in_percent_without_the_percent_is_an_error() {
        let mut o = order((10, 1), None);
        o.method = crate::payroll::documents::deduction_order::DeductionMethod::Percent;
        let error = o.percent_of_income().unwrap_err().to_string();
        assert!(error.contains("УТ-000001 від 01.10.2026"), "{error}");
        o.percent = Some(module_sdk_ledger::kernel::Percent::new(
            rust_decimal_macros::dec!(20),
        ));
        assert_eq!(
            o.percent_of_income().unwrap().value(),
            rust_decimal_macros::dec!(20)
        );
    }

    #[test]
    fn calendar_days_in_force() {
        let oct = Period::new(2026, 10).unwrap();
        let nov = Period::new(2026, 11).unwrap();
        // From 16.10, 16 of 31 days: 3 000,00 × 16 / 31 = 1 548,39.
        let o = order((10, 16), None);
        assert_eq!(days_in_force(&o, oct), Some((16, 31)));
        assert_eq!(part_of(a("3000"), &o, oct), a("1548.39"));
        assert_eq!(days_in_force(&o, nov), None);
        // Till 20.11, 20 of 30 days: 2 000,00.
        let o = order((10, 16), Some((11, 20)));
        assert_eq!(part_of(a("3000"), &o, nov), a("2000"));
        // From the first day, the whole month.
        let o = order((10, 1), None);
        assert_eq!(part_of(a("3000"), &o, oct), a("3000"));
        // The minimum 1 756,00 × 16 / 31 = 906,32.
        let o = order((10, 16), None);
        assert_eq!(part_of(a("1756"), &o, oct), a("906.32"));
    }
}
