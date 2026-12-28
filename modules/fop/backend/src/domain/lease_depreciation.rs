//! The depreciation of one object of an entrepreneur: the straight-line
//! method (пп. 177.4.7 ПКУ) over the term the entrepreneur set, not shorter than the minimum of
//! пп. 177.4.9 ПКУ. Порядок № 261 розд. III пп. 8–10: the amount of a month is a twelfth of the
//! annual one, the amount of a period is the amount of a month times the months.

use module_sdk_ledger::kernel::{Exact, Months, Rounding};
use module_sdk_ledger::prelude::*;

/// The amount of `period` for an object of the initial cost `cost` put into use in `start`: the
/// first month is the one after it, the last month takes the rest of the cost.
pub fn month_amount(cost: Amount, term: Months, start: Period, period: Period) -> Amount {
    let Ok(n) = u32::try_from(start.months_until(period)) else {
        return Amount::ZERO;
    };
    nth_amount(cost, term, n)
}

/// The amount of the month `n` of the term (the first one is 1); the last month takes the rest of
/// the cost, a month outside the term has none.
fn nth_amount(cost: Amount, term: Months, n: u32) -> Amount {
    if n == 0 || n > term.get() {
        return Amount::ZERO;
    }
    if n < term.get() {
        whole_month(cost, term)
    } else {
        cost - wear(cost, term, n - 1)
    }
}

/// A twelfth of the annual amount.
fn whole_month(cost: Amount, term: Months) -> Amount {
    Exact::from(cost)
        .checked_div(term.exact())
        // saturate: a term of zero months has no month to ask about
        .unwrap_or(Exact::ZERO)
        .round(Rounding::Kopeck)
}

/// The wear of the first `n` months of the term.
fn wear(cost: Amount, term: Months, n: u32) -> Amount {
    if n >= term.get() {
        return cost;
    }
    (Exact::from(whole_month(cost, term)) * Months::new(n).exact()).round(Rounding::Kopeck)
}

/// The amount of `period` for an object put into use in `start` and improved later: the annual
/// amount is the whole cost with the improvements over the term (Порядок № 261 розд. III пп. 7–9),
/// from the month after the improvement, until the cost is used up. Without improvements it is
/// [`month_amount`]. An object improved after the end of its term is written off by the same
/// formula (unverified: the Code says nothing of it).
pub fn improved_month_amount(
    cost: Amount,
    improvements: &[(Period, Amount)],
    term: Months,
    start: Period,
    period: Period,
) -> Amount {
    if improvements.is_empty() {
        return month_amount(cost, term, start, period);
    }
    let mut worn = Amount::ZERO;
    let mut amount = Amount::ZERO;
    for month in start.next().through(period) {
        let whole = improvements
            .iter()
            .filter(|(done, _)| *done < month)
            .fold(cost, |sum, (_, improvement)| sum + *improvement);
        let left = whole - worn;
        let regular = whole_month(whole, term);
        // The last month takes the residue of the rounding: under a kopeck for a month of the term.
        amount = if left - regular < Amount::from_scaled(i64::from(term.get())) {
            left
        } else {
            regular
        };
        worn += amount;
    }
    amount
}

/// A month of an object put into use on the single tax, after the entrepreneur moved to the general
/// system. The wear runs over the same term on both systems; the month of the transition has no
/// amount, and the term goes on from the next one, so it ends as many months later as there were
/// transitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AfterSingleTax {
    pub amount: Amount,
    /// The wear of the months before this one.
    pub wear: Amount,
    /// The months of the term before this one.
    pub months: Months,
    /// The last month with an amount.
    pub last: Period,
    /// The last month of the term counted from the use alone.
    pub end_of_term: Period,
}

/// The month `period` of an object put into use in `start` on the single tax; `transitions` are the
/// months in which the entrepreneur moved to the general system. `None`: the month has no amount.
pub fn after_single_tax(
    cost: Amount,
    term: Months,
    start: Period,
    transitions: &[Period],
    period: Period,
) -> Option<AfterSingleTax> {
    let moved = transitions
        .iter()
        .filter(|t| start < **t && **t <= period)
        .count();
    if transitions.contains(&period) {
        return None;
    }
    let moved = i32::try_from(moved).ok()?;
    let n = u32::try_from(start.months_until(period) - moved).ok()?;
    let amount = nth_amount(cost, term, n);
    if !amount.is_positive() {
        return None;
    }
    let end_of_term = start.add_months(i32::try_from(term.get()).ok()?);
    Some(AfterSingleTax {
        amount,
        wear: wear(cost, term, n - 1),
        months: Months::new(n - 1),
        last: end_of_term.add_months(moved),
        end_of_term,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Amount {
        s.parse().expect("an amount")
    }

    fn p(year: i32, month: u32) -> Period {
        Period::new(year, month).expect("a period")
    }

    /// The truck of the answer: 112 550,77 / 60 = 1 875,85; February–December 2026 — 20 634,35.
    #[test]
    fn the_first_month_is_the_one_after_the_use_starts() {
        let cost = a("112550.77");
        let of = |x: Period| month_amount(cost, Months::new(60), p(2026, 1), x);
        assert_eq!(of(p(2025, 12)), Amount::ZERO);
        assert_eq!(of(p(2026, 1)), Amount::ZERO);
        assert_eq!(of(p(2026, 2)), a("1875.85"));
        let year = (2..=12).fold(Amount::ZERO, |s, m| s + of(p(2026, m)));
        assert_eq!(year, a("20634.35"));
    }

    /// 1 000,00 over 3 months: 333,33 + 333,33 + 333,34, then nothing.
    #[test]
    fn the_last_month_takes_the_rest() {
        let cost = a("1000");
        let of = |x: Period| month_amount(cost, Months::new(3), p(2026, 1), x);
        assert_eq!(of(p(2026, 3)), a("333.33"));
        assert_eq!(of(p(2026, 4)), a("333.34"));
        assert_eq!(of(p(2026, 5)), Amount::ZERO);
    }

    /// 48 000,00 over 60 months, put into use in October 2026, the general system from January 2028:
    /// 14 months of wear on the single tax are 11 200,00; then 46 months of 800,00, 36 800,00 in
    /// all, 8 800,00 of them in 2028.
    #[test]
    fn after_the_single_tax_the_term_goes_on_from_the_month_after_the_transition() {
        let of = |x: Period| {
            after_single_tax(a("48000"), Months::new(60), p(2026, 10), &[p(2028, 1)], x)
        };
        assert_eq!(of(p(2028, 1)), None);
        let first = of(p(2028, 2)).expect("the first month");
        assert_eq!(first.amount, a("800"));
        assert_eq!(first.wear, a("11200"));
        assert_eq!(first.months, Months::new(14));
        assert_eq!(first.last, p(2031, 11));
        assert_eq!(first.end_of_term, p(2031, 10));
        let sum = |from: Period, to: Period| {
            from.through(to)
                .filter_map(of)
                .fold(Amount::ZERO, |s, m| s + m.amount)
        };
        assert_eq!(sum(p(2028, 1), p(2028, 12)), a("8800"));
        assert_eq!(sum(p(2028, 1), p(2035, 12)), a("36800"));
        assert_eq!(of(p(2031, 11)).expect("the last month").amount, a("800"));
        assert_eq!(of(p(2031, 12)), None);
    }

    /// 120 000,00 over 60 months from April 2026 is 2 000,00 a month; 60 000,00 of improvement
    /// finished in June make it 3 000,00 from July: 24 000,00 in 2026, the rest of 174 000,00 in 58
    /// months, through April 2031.
    #[test]
    fn an_improvement_raises_the_amount_from_the_next_month() {
        let of = |x: Period| {
            improved_month_amount(
                a("120000"),
                &[(p(2026, 6), a("60000"))],
                Months::new(60),
                p(2026, 3),
                x,
            )
        };
        assert_eq!(of(p(2026, 3)), Amount::ZERO);
        assert_eq!(of(p(2026, 6)), a("2000"));
        assert_eq!(of(p(2026, 7)), a("3000"));
        let sum =
            |from: Period, to: Period| from.through(to).map(of).fold(Amount::ZERO, |s, m| s + m);
        assert_eq!(sum(p(2026, 4), p(2026, 12)), a("24000"));
        assert_eq!(of(p(2031, 4)), a("3000"));
        assert_eq!(of(p(2031, 5)), Amount::ZERO);
        assert_eq!(sum(p(2026, 4), p(2035, 12)), a("180000"));
    }

    /// Two transitions: the months between them on the single tax are wear, and each month of a
    /// transition moves the end of the term by one.
    #[test]
    fn every_transition_moves_the_end_of_the_term_by_a_month() {
        let of = |x: Period| {
            after_single_tax(
                a("48000"),
                Months::new(60),
                p(2024, 10),
                &[p(2026, 1), p(2027, 1)],
                x,
            )
        };
        assert_eq!(of(p(2027, 1)), None);
        let m = of(p(2027, 2)).expect("a month");
        assert_eq!(m.months, Months::new(25));
        assert_eq!(m.wear, a("20000"));
        assert_eq!(m.last, p(2029, 12));
    }
}
