//! The income of a lessor recognized once, and the VAT of the rent paid (closing step 14
//! `finance.lease_straight_line`).
//!
//! The income of an operating lease is recognized evenly over the term (НП(С)БО 14 розд. III п. 8)
//! and only once (НП(С)БО 15 п. 5, 8). The acts of the services recognize the rent they name, so the
//! step books only what the acts leave: it accrues a month without an act and takes its accrual back
//! when a late act arrives.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::vat::liability;

/// The rent through a day, counted from one base day.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RentThrough {
    /// The straight-line amount.
    pub straight: Amount,
    /// The payments of the schedule due.
    pub scheduled: Amount,
    /// The part of those payments for the months passed
    /// ([`crate::domain::rent_month::paid_for_months`]): a quarter paid ahead is not supplied yet.
    pub for_months: Amount,
}

impl RentThrough {
    /// The rent of the services supplied: the straight-line amount, or the payments for the months
    /// passed when the contract puts the larger ones first.
    pub fn supplied(self) -> Amount {
        self.straight.max_of(self.for_months)
    }

    /// What the step has recognized through the day when the acts recognized `acts`: the straight-line
    /// amount less the acts. An act above the rent supplied (another service under the same contract)
    /// is an income of its own and takes nothing from the rent.
    pub fn by_step(self, acts: Amount) -> Amount {
        self.straight - acts.min_of(self.supplied())
    }
}

/// A receipt of rent: the amount with VAT and the VAT that it charged (zero for a payment whose
/// liabilities are not on 643).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaxedReceipt {
    pub gross: Amount,
    pub vat: Amount,
}

impl TaxedReceipt {
    /// The receipt if it charged liabilities, otherwise nothing: rent received without them leaves the
    /// VAT to the act.
    pub fn charged(self) -> Self {
        if self.vat.is_positive() {
            return self;
        }
        Self {
            gross: Amount::ZERO,
            vat: Amount::ZERO,
        }
    }
}

/// The part of `receipts` (in their order) earned by services of `supplied` with VAT: the amount
/// that charged VAT and that VAT, which the income closes on 643.
pub fn earned(receipts: impl IntoIterator<Item = TaxedReceipt>, supplied: Amount) -> TaxedReceipt {
    let mut out = TaxedReceipt {
        gross: Amount::ZERO,
        vat: Amount::ZERO,
    };
    let mut left = supplied.max_of(Amount::ZERO);
    for r in receipts {
        let take = r.gross.min_of(left);
        left -= take;
        if r.vat.is_positive() {
            out.gross += take;
            out.vat += liability::share(r.vat, take, r.gross);
        }
    }
    out
}

/// The part of a payment of `amount` that is a new first event, when the tenant owed `debt` on the
/// base day and has paid `before` since: the debt was a supply of an earlier period.
pub fn above_debt(amount: Amount, before: Amount, debt: Amount) -> Amount {
    let above = |paid: Amount| (paid - debt).max_of(Amount::ZERO);
    above(before + amount) - above(before)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::test_util::a;

    fn rent(straight: &str, scheduled: &str) -> RentThrough {
        RentThrough {
            straight: a(straight),
            scheduled: a(scheduled),
            for_months: a(scheduled),
        }
    }

    #[test]
    fn an_act_takes_the_place_of_the_step() {
        // No act: the step recognizes the whole month.
        assert_eq!(rent("24000", "24000").by_step(a("0")), a("24000"));
        // The act of the month.
        assert_eq!(rent("24000", "24000").by_step(a("24000")), a("0"));
        // Rent in arrears or one row at the end of the term: the schedule has nothing due yet.
        assert_eq!(rent("24000", "0").by_step(a("24000")), a("0"));
        // A free first month, then an act of 6 000 of the payments 30 000 over six months.
        assert_eq!(rent("5000", "0").by_step(a("0")), a("5000"));
        assert_eq!(rent("10000", "6000").by_step(a("6000")), a("4000"));
        // Larger payments first: the act of 12 000 of the 10 000 a month.
        assert_eq!(rent("10000", "12000").by_step(a("12000")), a("-2000"));
        // An act with a service above the rent keeps its income.
        assert_eq!(rent("24000", "24000").by_step(a("28000")), a("0"));
        // A quarter of 72 000 paid ahead: one month of it is supplied.
        let ahead = RentThrough {
            for_months: a("24000"),
            ..rent("24000", "72000")
        };
        assert_eq!(ahead.supplied(), a("24000"));
        assert_eq!(ahead.by_step(a("29000")), a("0"));
    }

    #[test]
    fn the_vat_earned_follows_the_receipts() {
        let paid = |g: &str, v: &str| TaxedReceipt {
            gross: a(g),
            vat: a(v),
        };
        // Two months paid ahead, one supplied.
        assert_eq!(
            earned([paid("57600", "9600")], a("28800")),
            paid("28800", "4800")
        );
        // Everything supplied: the VAT of the receipts to the kopeck.
        assert_eq!(
            earned([paid("100.01", "16.67"), paid("50", "8.33")], a("1000")),
            paid("150.01", "25")
        );
        // Rent paid ahead without liabilities on 643 is supplied first and closes none.
        assert_eq!(
            earned([paid("28800", "0"), paid("28800", "4800")], a("43200")),
            paid("14400", "2400")
        );
        assert_eq!(earned([], a("28800")), paid("0", "0"));
    }

    #[test]
    fn the_debt_of_an_earlier_period_is_paid_first() {
        assert_eq!(above_debt(a("28800"), a("0"), a("57600")), a("0"));
        assert_eq!(above_debt(a("57600"), a("28800"), a("57600")), a("28800"));
        assert_eq!(above_debt(a("28800"), a("90000"), a("57600")), a("28800"));
        // The tenant had paid ahead: the whole payment is new.
        assert_eq!(above_debt(a("28800"), a("0"), a("-500")), a("28800"));
    }
}
