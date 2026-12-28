//! The restart of the limitation period by an acknowledgement of a debt (ЦКУ ст. 264 ч. 1, 3): the
//! period is interrupted by an act of the debtor that shows it acknowledges the debt, then begins
//! anew, and the time before the interruption does not count. An acknowledgement after the period
//! has run out restarts nothing (КГС ВС, 10.06.2019, справа № 911/935/18, a supporting source), and
//! neither does one of a debt that is not due yet: its period has not begun to run (ст. 261 ч. 5).
//!
//! An acknowledgement of a part of the debt names no delivery, so it is taken to cover the parts
//! due last: the parts due first keep their own period, and the program warns rather than stays
//! silent (unverified: the Code names no order).

use module_sdk_ledger::prelude::*;

/// A part of a debt under a contract: when it fell due and since when its period runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DebtPart {
    /// The due date (ЦКУ ст. 261 ч. 5).
    pub due: Date,
    /// The due date, or the day of the last acknowledgement that restarted the period.
    pub since: Date,
    pub amount: Amount,
}

impl DebtPart {
    /// A part whose period runs from its due date.
    pub fn due(due: Date, amount: Amount) -> Self {
        DebtPart {
            due,
            since: due,
            amount,
        }
    }
}

/// An acknowledgement of a debt whose legal ground is confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Acknowledged {
    pub on: Date,
    pub amount: Amount,
}

/// The `parts` of a debt after the acknowledgements `acks`; `end` gives the last day of a period
/// that runs since a date (`None`: it does not end within the calendar). Ordered by due date.
pub fn restarted(
    mut parts: Vec<DebtPart>,
    acks: &[Acknowledged],
    end: impl Fn(Date) -> Option<Date>,
) -> Vec<DebtPart> {
    let mut acks = acks.to_vec();
    acks.sort_by_key(|a| a.on);
    for ack in acks {
        let mut left = ack.amount;
        parts.sort_by_key(|p| std::cmp::Reverse((p.due, p.since)));
        let mut next = Vec::with_capacity(parts.len() + 1);
        for p in parts {
            let running = p.since < ack.on && end(p.since).is_none_or(|last| last >= ack.on);
            let taken = if running && left.is_positive() {
                left.min_of(p.amount)
            } else {
                Amount::ZERO
            };
            left -= taken;
            if taken.is_positive() {
                next.push(DebtPart {
                    since: ack.on,
                    amount: taken,
                    ..p
                });
            }
            let rest = p.amount - taken;
            if rest.is_positive() {
                next.push(DebtPart { amount: rest, ..p });
            }
        }
        parts = next;
    }
    parts.sort_by_key(|p| (p.due, p.since));
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use proptest::prelude::*;

    fn d(s: &str) -> Date {
        s.parse().expect("date")
    }

    fn a(s: &str) -> Amount {
        s.parse().expect("amount")
    }

    /// Three years, no intervals.
    fn end(since: Date) -> Option<Date> {
        module_sdk_ledger::kernel::dates::checked_add_years(since, 3)
    }

    fn ack(on: &str, amount: &str) -> Acknowledged {
        Acknowledged {
            on: d(on),
            amount: a(amount),
        }
    }

    #[test]
    fn the_period_begins_anew_from_the_acknowledgement() {
        let parts = vec![DebtPart::due(d("2025-10-01"), a("1000"))];
        let got = restarted(parts, &[ack("2027-05-15", "1000")], end);
        assert_eq!(
            got,
            vec![DebtPart {
                due: d("2025-10-01"),
                since: d("2027-05-15"),
                amount: a("1000")
            }]
        );
    }

    #[test]
    fn an_acknowledgement_after_the_period_or_before_the_due_date_restarts_nothing() {
        let parts = vec![DebtPart::due(d("2025-10-01"), a("1000"))];
        // The last day of the period is 01.10.2028.
        for on in ["2028-10-02", "2025-09-30"] {
            assert_eq!(
                restarted(parts.clone(), &[ack(on, "1000")], end),
                parts,
                "{on}"
            );
        }
        assert_eq!(
            restarted(parts, &[ack("2028-10-01", "1000")], end)[0].since,
            d("2028-10-01")
        );
    }

    #[test]
    fn a_part_acknowledged_is_the_one_due_last() {
        let parts = vec![
            DebtPart::due(d("2025-10-01"), a("600")),
            DebtPart::due(d("2025-11-01"), a("400")),
        ];
        let got = restarted(parts, &[ack("2027-05-15", "500")], end);
        let sums: Vec<(Date, Amount)> = got.iter().map(|p| (p.since, p.amount)).collect();
        assert_eq!(
            sums,
            vec![
                (d("2025-10-01"), a("500")),
                (d("2027-05-15"), a("100")),
                (d("2027-05-15"), a("400")),
            ]
        );
    }

    proptest! {
        /// An acknowledgement moves no money and never shortens a period.
        #[test]
        fn the_debt_stays_and_no_period_gets_shorter(
            parts in proptest::collection::vec((0i64..2000, 1i64..100_000), 1..6),
            acks in proptest::collection::vec((0i64..3000, 1i64..300_000), 0..5),
        ) {
            let day = |n: i64| d("2024-01-01") + chrono::Duration::days(n);
            let parts: Vec<DebtPart> = parts
                .iter()
                .map(|(n, uah)| DebtPart::due(day(*n), a(&uah.to_string())))
                .collect();
            let acks: Vec<Acknowledged> = acks
                .iter()
                .map(|(n, uah)| Acknowledged { on: day(*n), amount: a(&uah.to_string()) })
                .collect();
            let total: Amount = parts.iter().map(|p| p.amount).sum();
            let got = restarted(parts, &acks, end);
            prop_assert_eq!(got.iter().map(|p| p.amount).sum::<Amount>(), total);
            prop_assert!(got.iter().all(|p| p.since >= p.due && p.amount.is_positive()));
        }
    }
}
