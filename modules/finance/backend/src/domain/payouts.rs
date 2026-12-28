//! Which payments settle which accrued income of an individual ([`allocate`]): the dividends of a
//! participant, the interest of a lender.
//!
//! The tax agent withholds the ПДФО and the military levy when it accrues the income (ПКУ
//! пп. 170.4.3, 170.5.4: «остаточно оподатковуються … під час їх нарахування»), so the individual is
//! paid what is left after them. The 4ДФ of the month of a payment shows the income paid before the
//! taxes (графа 3) and the taxes that fall on it (графи 4, 5; Порядок № 4 розд. IV, practice of ДПС,
//! (unverified)). The payments settle the accruals of the same key (a participant, a loan contract)
//! in the order of the accruals (FIFO). A part of a payment takes the same share of the gross income
//! and of each tax as of the net amount, and the last payment of an accrual takes the remainder (no
//! kopeck drifts).

use std::collections::{BTreeMap, VecDeque};

use module_sdk_ledger::kernel::{Amount, Date, Id};

/// The income accrued to one key by one document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub doc: Id,
    pub date: Date,
    /// The participant (dividends) or the contract (interest).
    pub key: String,
    /// What is due in money after the taxes, in the currency of the settlement.
    pub net: Amount,
    /// The income accrued, in hryvnias.
    pub gross: Amount,
    /// The ПДФО and the military levy withheld at the accrual, in hryvnias.
    pub pdfo: Amount,
    pub military_levy: Amount,
}

/// A payment to one key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pay {
    pub payment: Id,
    pub date: Date,
    pub key: Option<String>,
    /// Paid, in the currency of the settlement.
    pub net: Amount,
    /// The same in hryvnias.
    pub uah: Amount,
}

/// The part of a payment that settles one accrual. `doc: None` is a payment above the accruals, or
/// without a key: its gross is its amount in hryvnias.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Portion {
    pub payment: Id,
    pub date: Date,
    pub key: Option<String>,
    pub doc: Option<Id>,
    /// The date of the accrual it settles.
    pub accrued_on: Option<Date>,
    pub net: Amount,
    pub gross: Amount,
    pub pdfo: Amount,
    pub military_levy: Amount,
}

/// What of a line is still unpaid.
struct Open {
    line: Line,
    net_left: Amount,
    gross_left: Amount,
    pdfo_left: Amount,
    ml_left: Amount,
}

impl Open {
    fn of(line: &Line) -> Self {
        Open {
            net_left: line.net,
            gross_left: line.gross,
            pdfo_left: line.pdfo,
            ml_left: line.military_levy,
            line: line.clone(),
        }
    }

    /// Takes `take` of the net off the line; the whole rest takes every remainder.
    fn settle(&mut self, p: &Pay, take: Amount) -> Portion {
        let full = take == self.net_left;
        let share = |total: Amount, rest: Amount| -> Amount {
            if full {
                rest
            } else {
                Amount::new(take.decimal() * total.decimal() / self.line.net.decimal())
            }
        };
        let gross = share(self.line.gross, self.gross_left);
        let pdfo = share(self.line.pdfo, self.pdfo_left);
        let military_levy = share(self.line.military_levy, self.ml_left);
        self.net_left -= take;
        self.gross_left -= gross;
        self.pdfo_left -= pdfo;
        self.ml_left -= military_levy;
        Portion {
            payment: p.payment,
            date: p.date,
            key: Some(self.line.key.clone()),
            doc: Some(self.line.doc),
            accrued_on: Some(self.line.date),
            net: take,
            gross,
            pdfo,
            military_levy,
        }
    }
}

/// Settles the payments (in date order) against the lines of the same key (in date order), FIFO.
pub fn allocate(lines: &[Line], pays: &[Pay]) -> Vec<Portion> {
    let mut open: BTreeMap<String, VecDeque<Open>> = BTreeMap::new();
    let mut sorted: Vec<&Line> = lines.iter().collect();
    sorted.sort_by_key(|l| l.date);
    for l in sorted {
        if l.net.is_positive() {
            open.entry(l.key.clone())
                .or_default()
                .push_back(Open::of(l));
        }
    }

    let mut pays: Vec<&Pay> = pays.iter().collect();
    pays.sort_by_key(|p| p.date);
    let mut out = Vec::new();
    for p in pays {
        let mut left = p.net;
        if let Some(key) = &p.key
            && let Some(queue) = open.get_mut(key)
        {
            while left.is_positive() {
                let Some(o) = queue.front_mut() else { break };
                let take = left.min_of(o.net_left);
                out.push(o.settle(p, take));
                left -= take;
                if o.net_left.is_zero() {
                    queue.pop_front();
                }
            }
        }
        if left.is_positive() {
            // The hryvnias of the part left: all of them, unless a part settled an accrual.
            let gross = if left == p.net {
                p.uah
            } else {
                Amount::new(left.decimal() * p.uah.decimal() / p.net.decimal())
            };
            out.push(Portion {
                payment: p.payment,
                date: p.date,
                key: p.key.clone(),
                doc: None,
                accrued_on: None,
                net: left,
                gross,
                pdfo: Amount::ZERO,
                military_levy: Amount::ZERO,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn d(s: &str) -> Date {
        s.parse().unwrap()
    }

    fn pay(id: u128, date: &str, key: Option<&str>, net: &str) -> Pay {
        Pay {
            payment: Id::from_u128(id),
            date: d(date),
            key: key.map(str::to_string),
            net: a(net),
            uah: a(net),
        }
    }

    #[test]
    fn a_payment_in_two_halves_takes_the_remainder_last() {
        // 300 000,00 − 15 000,00 − 15 000,00 = 270 000,00 to pay
        let lines = [Line {
            doc: Id::from_u128(1),
            date: d("2026-12-15"),
            key: "a".into(),
            net: a("270000"),
            gross: a("300000"),
            pdfo: a("15000"),
            military_levy: a("15000"),
        }];
        let p = allocate(
            &lines,
            &[
                pay(2, "2027-01-11", Some("a"), "100000"),
                pay(3, "2027-02-20", Some("a"), "170000"),
            ],
        );
        // 100 000 × 300 000 / 270 000 = 111 111,111… → 111 111,11; taxes 5 555,555… → 5 555,56
        assert_eq!(p[0].gross, a("111111.11"));
        assert_eq!(p[0].pdfo, a("5555.56"));
        // The remainder: 300 000 − 111 111,11 = 188 888,89; 15 000 − 5 555,56 = 9 444,44.
        assert_eq!(p[1].gross, a("188888.89"));
        assert_eq!(p[1].pdfo, a("9444.44"));
        assert_eq!(p[1].military_levy, a("9444.44"));
    }

    #[test]
    fn a_payment_above_the_accruals_is_gross() {
        let p = allocate(&[], &[pay(2, "2027-01-11", None, "1000")]);
        assert_eq!((p[0].gross, p[0].doc), (a("1000"), None));
    }

    /// The net is in the currency of the settlement, the income and its taxes in hryvnias.
    #[test]
    fn a_currency_payment_settles_the_hryvnias_of_the_accrual() {
        // 98,63 USD × 42,00 = 4 142,46; to pay 75,95 USD
        let lines = [Line {
            doc: Id::from_u128(1),
            date: d("2026-11-30"),
            key: "loan".into(),
            net: a("75.95"),
            gross: a("4142.46"),
            pdfo: a("745.64"),
            military_levy: a("207.12"),
        }];
        let p = allocate(
            &lines,
            &[Pay {
                uah: a("3205.09"),
                ..pay(2, "2026-12-01", Some("loan"), "75.95")
            }],
        );
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].gross, p[0].pdfo), (a("4142.46"), a("745.64")));
    }
}
