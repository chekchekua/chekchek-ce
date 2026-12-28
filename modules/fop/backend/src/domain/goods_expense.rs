//! When the cost of goods is an expense of an entrepreneur on the general system. Pure.
//!
//! Графа 6 of the form of Порядок № 261: «вартість придбаних товарно-матеріальних цінностей, що
//! реалізовані/використані у виробництві продукції, товарів (наданні робіт, послуг)», and a
//! document «що засвідчує факт оплати» (графа 5). So of every pool of goods (a receipt, or an item
//! at the average cost) the expense is the smaller of what the supplier was paid and what is sold
//! or used: the money covers the goods sold first (the law does not say which units a part payment
//! covers).

use module_sdk_ledger::prelude::*;

use crate::domain::payment_matching::split;

/// A change of a pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Paid to the supplier. `past`: an earlier year's payment that the former rule put into the
    /// expenses of that year whole.
    Paid {
        amount: Amount,
        past: bool,
    },
    Used(Amount),
}

/// The expense of a pool so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PoolState {
    paid: Amount,
    used: Amount,
    /// The expenses of the past years hold it already.
    past: Amount,
    /// The part of `past` that was sold or used by the end of the past years: what stays in them
    /// after the clarifying returns.
    kept: Amount,
    corrected: bool,
}

impl PoolState {
    /// The expense that is in the books of no past year.
    fn expense(&self) -> Amount {
        let expense = self.covered();
        if self.corrected {
            expense - self.kept
        } else {
            (expense - self.past).max_of(Amount::ZERO)
        }
    }

    /// What is both paid for and used. A price cut may come before the buyer's money for the goods
    /// it is for: such a pool has no expense yet, not a negative one.
    pub fn covered(&self) -> Amount {
        self.paid.min_of(self.used).max_of(Amount::ZERO)
    }

    /// Applies the change and returns what it adds to the expenses (a return takes out).
    pub fn apply(&mut self, change: Change) -> Amount {
        let before = self.expense();
        match change {
            Change::Paid { amount, past } => {
                self.paid += amount;
                if past {
                    self.past += amount;
                }
            }
            Change::Used(amount) => self.used += amount,
        }
        self.expense() - before
    }

    /// The past years end here.
    pub fn end_past(&mut self) {
        self.kept = self.past.min_of(self.covered());
    }

    /// The past years are corrected by clarifying returns: their expenses keep only what was sold
    /// or used by then. Returns the cost of the goods sold since, an expense of this year now.
    pub fn correct_past(&mut self) -> Amount {
        let before = self.expense();
        self.corrected = true;
        self.expense() - before
    }

    /// The cost of the goods the supplier is paid for.
    pub fn paid(&self) -> Amount {
        self.paid
    }

    /// The cost of the goods sold that the supplier is not paid for.
    pub fn unpaid(&self) -> Amount {
        (self.used - self.paid).max_of(Amount::ZERO)
    }

    /// The goods in the expenses of the past years that were neither sold nor used by their end.
    pub fn past_unsold(&self) -> Amount {
        self.past - self.kept
    }
}

/// The payments for the goods of a pool in time order: which documents confirm an expense. The
/// money covers the goods sold first, so the earlier payments are used up first.
#[derive(Debug, Clone, Default)]
pub struct Payments(Vec<(Id, Amount)>);

impl Payments {
    /// Adds a payment. Money returned (negative) is taken out of the same document first, then out
    /// of the latest ones.
    pub fn add(&mut self, document: Id, amount: Amount) {
        if amount.is_positive() {
            self.0.push((document, amount));
            return;
        }
        let mut back = -amount;
        for same in [true, false] {
            for (of, left) in self.0.iter_mut().rev() {
                if (*of == document) == same {
                    let taken = back.min_of(*left);
                    *left -= taken;
                    back -= taken;
                }
            }
        }
        self.0.retain(|(_, left)| left.is_positive());
    }

    /// The documents of the money between the two sums counted from the first payment.
    pub fn between(&self, a: Amount, b: Amount) -> Vec<Id> {
        let (from, to) = (a.min_of(b), a.max_of(b));
        let mut sum = Amount::ZERO;
        let mut out = Vec::new();
        for (document, amount) in &self.0 {
            let start = sum;
            sum += *amount;
            if start < to && sum > from && !out.contains(document) {
                out.push(*document);
            }
        }
        out
    }
}

/// What of the payments for a receipt is for the goods it `left` in the stock on the day the method
/// of valuing changed to the average cost, by the items: the money covers first the goods `sold` by
/// the former method, and the rest is divided by the cost of the goods left. So the expenses are
/// never more than the money, and goods paid for and sold whole are an expense whole.
pub fn paid_for_left(paid: Amount, sold: Amount, left: &[Amount]) -> Vec<Amount> {
    let whole: Amount = left.iter().copied().sum();
    split((paid - sold).max_of(Amount::ZERO).min_of(whole), left)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn run(changes: &[Change]) -> Vec<Amount> {
        let mut state = PoolState::default();
        changes.iter().map(|c| state.apply(*c)).collect()
    }

    fn paid(s: &str) -> Change {
        Change::Paid {
            amount: a(s),
            past: false,
        }
    }

    /// 44 000.00 and 44 000.00 paid; the goods sold are of the first payment, then of both.
    #[test]
    fn an_expense_is_confirmed_by_the_payments_in_order() {
        let (first, second) = (Id::new(), Id::new());
        let mut payments = Payments::default();
        payments.add(first, a("44000"));
        payments.add(second, a("44000"));
        assert_eq!(payments.between(a("0"), a("22000")), vec![first]);
        assert_eq!(
            payments.between(a("22000"), a("55000")),
            vec![first, second]
        );
        assert_eq!(payments.between(a("55000"), a("44000")), vec![second]);
        assert_eq!(payments.between(a("44000"), a("44000")), Vec::<Id>::new());
        // The supplier returned 50 000.00: the second payment whole and 6 000.00 of the first.
        payments.add(second, a("-50000"));
        assert_eq!(payments.between(a("0"), a("88000")), vec![first]);
    }

    /// 1 000.00 of flour and 1 000.00 of sugar by one receipt; flour for 400.00 sold before the
    /// change.
    #[test]
    fn the_money_over_the_goods_sold_is_for_the_goods_left() {
        let of = |paid: &str| paid_for_left(a(paid), a("400"), &[a("600"), a("1000")]);
        assert_eq!(of("300"), vec![a("0"), a("0")]);
        assert_eq!(of("1000"), vec![a("225"), a("375")]);
        assert_eq!(of("2000"), vec![a("600"), a("1000")]);
        // A part of the goods was lost: the money for them is for no other goods.
        assert_eq!(of("2500"), vec![a("600"), a("1000")]);
    }

    /// 80 units for 88 000.00, half of the price paid; 20 and 30 units sold, then the rest is paid.
    #[test]
    fn a_part_payment_covers_the_goods_sold() {
        assert_eq!(
            run(&[
                paid("44000"),
                Change::Used(a("22000")),
                Change::Used(a("33000")),
                paid("44000"),
            ]),
            vec![a("0"), a("22000"), a("22000"), a("11000")]
        );
    }

    #[test]
    fn goods_sold_before_the_payment_wait_for_it() {
        assert_eq!(
            run(&[Change::Used(a("10000")), paid("10000")]),
            vec![a("0"), a("10000")]
        );
    }

    #[test]
    fn a_return_takes_the_expense_back() {
        assert_eq!(
            run(&[paid("100"), Change::Used(a("40")), Change::Used(a("-10"))]),
            vec![a("0"), a("40"), a("-10")]
        );
    }

    /// Paid in a past year whole: never an expense twice.
    #[test]
    fn what_a_past_year_holds_is_no_expense_again() {
        let mut state = PoolState::default();
        let past = Change::Paid {
            amount: a("50000"),
            past: true,
        };
        assert_eq!(state.apply(past), a("0"));
        assert_eq!(state.apply(Change::Used(a("30000"))), a("0"));
        state.end_past();
        assert_eq!(state.past_unsold(), a("20000"));
        assert_eq!(state.apply(paid("10000")), a("0"));
        assert_eq!(state.apply(Change::Used(a("25000"))), a("5000"));
    }

    /// The past year is corrected: what was not sold then is an expense when sold.
    #[test]
    fn after_a_clarifying_return_the_unsold_goods_are_an_expense_when_sold() {
        let mut state = PoolState::default();
        let _ = state.apply(Change::Paid {
            amount: a("50000"),
            past: true,
        });
        let _ = state.apply(Change::Used(a("30000")));
        state.end_past();
        assert_eq!(state.apply(Change::Used(a("4000"))), a("0"));
        assert_eq!(state.correct_past(), a("4000"));
        assert_eq!(state.apply(Change::Used(a("16000"))), a("16000"));
    }
}
