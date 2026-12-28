//! The revenue earned under a contract before its act (НП(С)БО 15 «Дохід» п. 10–14): the pure part of
//! the step `closing.accrued_revenue`. The step keeps two cumulative corrections of the revenue by
//! the acts: what is earned over the billed (Дт 361 Кт 703) and what is billed over the earned (Дт 703
//! Кт 681). Every month it posts only the change of each.

use chrono::NaiveDate;
use module_sdk_ledger::analytics::revenue_methods::{Dated, MethodRecord, RevenueMethod};
use module_sdk_ledger::kernel::{Amount, Exact, Hours, Rounding};
use module_sdk_ledger::typed::Account;

/// Where the part of the acts over the earned revenue waits (a provisional decision):
/// 681, a liability to the customer. This is the only place of the choice.
pub fn billed_over_earned() -> Account {
    module_sdk_ledger::acc::ADVANCES_RECEIVED.account()
}

/// The two corrections, cumulative at the end of a month.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Corrections {
    /// Earned, not billed yet.
    pub accrued: Amount,
    /// Billed, not earned yet.
    pub deferred: Amount,
}

impl Corrections {
    /// The corrections that make the revenue of the books equal `earned` when the acts gave
    /// `billed`.
    pub fn of(earned: Amount, billed: Amount) -> Self {
        Corrections {
            accrued: (earned - billed).max_of(Amount::ZERO),
            deferred: (billed - earned).max_of(Amount::ZERO),
        }
    }

    pub fn is_zero(&self) -> bool {
        self.accrued.is_zero() && self.deferred.is_zero()
    }
}

/// П. 10–11, the stage of completion by the share of the costs incurred in the expected total
/// costs. A completed contract has earned its whole price, whatever the costs were.
pub fn by_stage(price: Amount, incurred: Amount, expected: Amount, completed: bool) -> Amount {
    if completed || incurred >= expected {
        return price;
    }
    match Exact::from(incurred.max_of(Amount::ZERO)).checked_div(Exact::from(expected)) {
        Some(share) => price.pro_rata(share, Rounding::Kopeck),
        None => Amount::ZERO,
    }
}

/// П. 13: the costs that the customer will reimburse, at most the price of the contract.
pub fn recoverable(price: Option<Amount>, incurred: Amount) -> Amount {
    let incurred = incurred.max_of(Amount::ZERO);
    match price {
        Some(price) => incurred.min_of(price),
        None => incurred,
    }
}

/// The first day of the hourly run that is in force on `date`: the first record of the method
/// after the last record of another one.
pub fn hourly_since(
    methods: &[Dated<MethodRecord>],
    date: NaiveDate,
) -> Option<&Dated<MethodRecord>> {
    let mut start = None;
    for m in methods.iter().filter(|m| m.from <= date) {
        if m.value.revenue_method != RevenueMethod::Hourly {
            start = None;
        } else if start.is_none() {
            start = Some(m);
        }
    }
    start
}

/// The amount of a month of an hourly contract.
pub fn of_hours(hours: Hours, price: Amount) -> Amount {
    (Exact::from(price) * Exact::new(hours.value())).round(Rounding::Kopeck)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    /// 600 000 × 150/400 = 225 000 against an act of 300 000; 600 000 × 250/400 = 375 000.
    #[test]
    fn the_acts_ahead_of_the_earned_revenue_wait() {
        let earned = by_stage(a("600000"), a("150000"), a("400000"), false);
        assert_eq!(earned, a("225000"));
        let dec = Corrections::of(earned, a("300000"));
        assert_eq!((dec.accrued, dec.deferred), (Amount::ZERO, a("75000")));
        let earned = by_stage(a("600000"), a("250000"), a("400000"), false);
        let jan = Corrections::of(earned, a("300000"));
        assert_eq!((jan.accrued, jan.deferred), (a("75000"), Amount::ZERO));
    }

    #[test]
    fn a_completed_contract_has_earned_its_price() {
        assert_eq!(
            by_stage(a("600000"), a("390000"), a("400000"), true),
            a("600000")
        );
        assert_eq!(
            by_stage(a("600000"), a("410000"), a("400000"), false),
            a("600000")
        );
        assert_eq!(recoverable(Some(a("100000")), a("120000")), a("100000"));
        assert_eq!(recoverable(None, a("120000")), a("120000"));
    }

    #[test]
    fn hours_by_the_price_of_an_hour() {
        assert_eq!(of_hours(Hours::from_int(160), a("1500")), a("240000"));
    }
}
