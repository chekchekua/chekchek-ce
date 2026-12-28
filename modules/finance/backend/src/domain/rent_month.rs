//! The months whose rent the payments of a schedule are for. A schedule names only the dates of the
//! payments, and the rent of a month is often paid in the next one («до 5-го числа наступного
//! місяця»): the VAT of a service not yet paid belongs to the month of the service (п. 198.2 ПКУ:
//! the first event), not to that of the payment.

use chrono::NaiveDate;
use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::prelude::*;

/// The month of each payment of `dates` (in their order) under a lease of `term`.
///
/// Monthly payments are matched to the months of the term in order when each falls next to its
/// month: a payment for every month of the term, or payments in arrears that end with the term
/// after months free at its start. Otherwise (quarterly, one payment for the term, a month free at
/// its end) the month is that of the date, within the term.
pub fn months_paid_for(dates: &[NaiveDate], (start, end): (NaiveDate, NaiveDate)) -> Vec<Period> {
    let months = months_of((start, end));
    let by_date = || {
        dates
            .iter()
            .map(|d| Period::of((*d).clamp(start, end)))
            .collect()
    };
    let Some(free) = months.len().checked_sub(dates.len()) else {
        return by_date();
    };
    let paid: Vec<Period> = months.into_iter().skip(free).collect();
    let next_to = |date: &NaiveDate, month: &Period| {
        let due = Period::of(*date);
        due == *month || due == month.next() || (free == 0 && due.next() == *month)
    };
    if dates.iter().zip(&paid).all(|(d, m)| next_to(d, m)) {
        paid
    } else {
        by_date()
    }
}

/// The months of a lease of the term.
fn months_of((start, end): (NaiveDate, NaiveDate)) -> Vec<Period> {
    std::iter::successors(Some(Period::of(start)), |p| Some(p.next()))
        .take_while(|p| p.first_day() <= end)
        .collect()
}

/// The first month of each payment of `dates` when they divide the term evenly (quarters) and each
/// is paid ahead: in the first month of its part or in the month before it.
fn parts_paid_ahead(dates: &[NaiveDate], term: (NaiveDate, NaiveDate)) -> Option<Vec<Period>> {
    let months = months_of(term);
    let part = months.len().checked_div(dates.len())?;
    if part < 2 || part * dates.len() != months.len() {
        return None;
    }
    let firsts: Vec<Period> = months.into_iter().step_by(part).collect();
    let ahead = |(date, first): (&NaiveDate, &Period)| {
        let due = Period::of(*date);
        due == *first || due.next() == *first
    };
    dates.iter().zip(&firsts).all(ahead).then_some(firsts)
}

/// The part of the payments `rows` (in the order of their dates) under a lease of `term` that is for
/// the months through that of `day`. A payment is for the months from its first one
/// ([`parts_paid_ahead`], [`months_paid_for`]) up to that of the next payment, the last one up to
/// the end of the term: a quarter paid ahead is earned month by month.
pub fn paid_for_months(
    rows: &[(NaiveDate, Amount)],
    term: (NaiveDate, NaiveDate),
    day: NaiveDate,
) -> Amount {
    let dates: Vec<NaiveDate> = rows.iter().map(|(date, _)| *date).collect();
    let firsts = match parts_paid_ahead(&dates, term) {
        Some(firsts) => firsts,
        None => months_paid_for(&dates, term),
    };
    let after_term = Period::of(term.1).next();
    let mut sum = Amount::ZERO;
    for (i, (first, (_, amount))) in firsts.iter().copied().zip(rows).enumerate() {
        let next = firsts[i..]
            .iter()
            .copied()
            .filter(|m| *m > first)
            .fold(after_term, |next, m| next.min(m));
        let months: Vec<Period> = std::iter::successors(Some(first), |p| Some(p.next()))
            .take_while(|p| *p < next)
            .collect();
        let passed = months.iter().filter(|p| p.first_day() <= day).count();
        sum += share(*amount, passed, months.len());
    }
    sum
}

/// `amount` × `part` / `whole`, to the kopeck; all of it for the whole.
fn share(amount: Amount, part: usize, whole: usize) -> Amount {
    let count = |n: usize| Exact::new(n.into());
    match (Exact::from(amount) * count(part)).checked_div(count(whole)) {
        Some(share) if part < whole => share.round(Rounding::Kopeck),
        Some(_) | None => amount,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::test_util::{a, d};

    #[test]
    fn a_payment_is_for_the_months_up_to_the_next_one() {
        let quarter = (d("2026-10-01"), d("2026-12-31"));
        let ahead = [(d("2026-10-01"), a("86400"))];
        let through = |rows: &[(NaiveDate, Amount)], day: &str| {
            paid_for_months(rows, quarter, d(day)).to_string()
        };
        // 86 400 / 3 = 28 800 a month.
        assert_eq!(through(&ahead, "2026-09-30"), a("0").to_string());
        assert_eq!(through(&ahead, "2026-10-31"), a("28800").to_string());
        assert_eq!(through(&ahead, "2026-11-30"), a("57600").to_string());
        assert_eq!(through(&ahead, "2026-12-31"), a("86400").to_string());
        // The first month costs more, and is paid by two payments.
        let first_dearer = [
            (d("2026-10-05"), a("10000")),
            (d("2026-10-20"), a("4400")),
            (d("2026-11-05"), a("10800")),
            (d("2026-12-05"), a("10800")),
        ];
        assert_eq!(through(&first_dearer, "2026-10-31"), a("14400").to_string());
        assert_eq!(through(&first_dearer, "2026-11-30"), a("25200").to_string());
        // Every month is paid by the 25th of the month before it.
        let monthly = ["2026-10-01", "2026-10-25", "2026-11-25"].map(|day| (d(day), a("28800")));
        assert_eq!(through(&monthly, "2026-10-31"), a("28800").to_string());
        assert_eq!(through(&monthly, "2026-11-30"), a("57600").to_string());
        assert_eq!(through(&monthly, "2026-12-31"), a("86400").to_string());
    }

    #[test]
    fn a_quarter_paid_in_the_month_before_it_is_for_its_three_months() {
        let half = (d("2027-01-01"), d("2027-06-30"));
        let rows = [(d("2026-12-25"), a("90000")), (d("2027-03-25"), a("90000"))];
        let through = |day: &str| paid_for_months(&rows, half, d(day)).to_string();
        assert_eq!(through("2027-01-31"), a("30000").to_string());
        assert_eq!(through("2027-03-31"), a("90000").to_string());
        assert_eq!(through("2027-04-30"), a("120000").to_string());
        assert_eq!(through("2027-06-30"), a("180000").to_string());
    }

    fn months(dates: &[&str], term: (&str, &str)) -> Vec<String> {
        let dates: Vec<NaiveDate> = dates.iter().map(|s| d(s)).collect();
        months_paid_for(&dates, (d(term.0), d(term.1)))
            .iter()
            .map(|p| p.to_string())
            .collect()
    }

    #[test]
    fn a_payment_for_every_month_pays_for_the_months_in_order() {
        let quarter = ("2026-10-01", "2026-12-31");
        let paid = ["2026-10", "2026-11", "2026-12"];
        // Within the month, in the next month (the last payment by the end of the term), in advance.
        assert_eq!(
            months(&["2026-10-05", "2026-11-05", "2026-12-05"], quarter),
            paid
        );
        assert_eq!(
            months(&["2026-11-05", "2026-12-05", "2026-12-31"], quarter),
            paid
        );
        assert_eq!(
            months(&["2026-09-25", "2026-10-25", "2026-11-25"], quarter),
            paid
        );
    }

    #[test]
    fn free_months_at_the_start_are_left_out() {
        let half = ("2026-07-01", "2026-12-31");
        let paid = ["2026-09", "2026-10", "2026-11", "2026-12"];
        // In arrears, and within the month.
        let arrears = ["2026-10-05", "2026-11-05", "2026-12-05", "2026-12-31"];
        assert_eq!(months(&arrears, half), paid);
        let within = ["2026-09-05", "2026-10-05", "2026-11-05", "2026-12-05"];
        assert_eq!(months(&within, half), paid);
    }

    #[test]
    fn other_schedules_keep_the_months_of_their_dates() {
        let half = ("2026-07-01", "2026-12-31");
        // The last month is free: the payments are not moved to it.
        let last_free = [
            "2026-07-05",
            "2026-08-05",
            "2026-09-05",
            "2026-10-05",
            "2026-11-05",
        ];
        assert_eq!(
            months(&last_free, half),
            ["2026-07", "2026-08", "2026-09", "2026-10", "2026-11"]
        );
        assert_eq!(
            months(&["2026-09-30", "2026-12-31"], half),
            ["2026-09", "2026-12"]
        );
        assert_eq!(months(&["2026-06-20"], half), ["2026-07"]);
        // More payments than months.
        assert_eq!(
            months(
                &["2026-07-01", "2026-07-20", "2026-07-31"],
                ("2026-07-01", "2026-08-31")
            ),
            ["2026-07", "2026-07", "2026-07"]
        );
    }
}
