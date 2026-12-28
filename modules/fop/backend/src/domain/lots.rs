//! The receipts of a buyer that are in the income and not refunded yet. A refund takes the latest
//! receipts first (LIFO: an advance not yet shipped is the latest one); a correction of the income of
//! a payment changes the receipts of that payment. Pure.

use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::prelude::*;

use crate::model::status::RateClass;

/// A receipt of a buyer not yet refunded: its document, its date, its income and its rate class.
#[derive(Debug, Clone, PartialEq)]
pub struct Lot {
    pub document: Id,
    pub date: Date,
    pub amount: Amount,
    pub class: Option<RateClass>,
}

/// The receipts a refund took, the latest first, and the amount that no receipt covers.
#[derive(Debug, Clone, PartialEq)]
pub struct Taken {
    pub parts: Vec<Lot>,
    pub uncovered: Amount,
}

impl Taken {
    pub fn nothing(uncovered: Amount) -> Self {
        Taken {
            parts: Vec::new(),
            uncovered,
        }
    }
}

/// Takes `amount` from the latest receipts.
pub fn take(lots: &mut Vec<Lot>, amount: Amount) -> Taken {
    take_where(lots, amount, |_| true)
}

/// Takes `amount` from the receipts of one document, the latest part first: the income over the
/// limit before the income within it.
pub fn take_of(lots: &mut Vec<Lot>, document: Id, amount: Amount) -> Taken {
    take_where(lots, amount, |lot| lot.document == document)
}

/// Takes a reduction of the income of the payment `document` of the day `paid`: from its receipts, and
/// what a refund took of them before, from the receipts of the buyer that came earlier the same
/// year, the latest first. A receipt that came later was not there for the refund, and one of
/// another year is of another declaration: nothing is taken from them.
pub fn take_corrected(lots: &mut Vec<Lot>, (document, paid): (Id, Date), amount: Amount) -> Taken {
    let mut taken = take_of(lots, document, amount);
    let rest = take_where(lots, taken.uncovered, |lot| {
        lot.date <= paid && Year::of(lot.date) == Year::of(paid)
    });
    taken.parts.extend(rest.parts);
    taken.uncovered = rest.uncovered;
    taken
}

fn take_where(lots: &mut Vec<Lot>, amount: Amount, of: impl Fn(&Lot) -> bool) -> Taken {
    let mut left = amount;
    let mut parts = Vec::new();
    for lot in lots.iter_mut().rev().filter(|lot| of(lot)) {
        if !left.is_positive() {
            break;
        }
        let part = lot.amount.min_of(left);
        parts.push(Lot {
            amount: part,
            ..lot.clone()
        });
        lot.amount -= part;
        left -= part;
    }
    lots.retain(|lot| lot.amount.is_positive());
    Taken {
        parts,
        uncovered: left,
    }
}

/// Puts a receipt after those of its day and before the later ones.
pub fn put(lots: &mut Vec<Lot>, lot: Lot) {
    let at = lots.partition_point(|l| l.date <= lot.date);
    lots.insert(at, lot);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lot(document: Id, day: &str, amount: i64, class: RateClass) -> Lot {
        Lot {
            document,
            date: day.parse().unwrap(),
            amount: Amount::from_int(amount),
            class: Some(class),
        }
    }

    fn sums(lots: &[Lot]) -> Vec<Amount> {
        lots.iter().map(|l| l.amount).collect()
    }

    #[test]
    fn a_refund_takes_the_latest_receipts() {
        let mut lots = vec![
            lot(Id::new(), "2027-01-10", 100, RateClass::R5),
            lot(Id::new(), "2027-02-10", 50, RateClass::R5),
        ];
        let taken = take(&mut lots, Amount::from_int(70));
        assert_eq!(
            sums(&taken.parts),
            [Amount::from_int(50), Amount::from_int(20)]
        );
        assert_eq!(sums(&lots), [Amount::from_int(80)]);
        assert_eq!(
            take(&mut lots, Amount::from_int(100)).uncovered,
            Amount::from_int(20)
        );
    }

    /// Аванс 100 перевищив ліміт на 30: зменшення на 40 знімає спершу частину за ставкою 15 %.
    #[test]
    fn a_correction_takes_the_receipts_of_its_payment() {
        let (advance, later) = (Id::new(), Id::new());
        let mut lots = vec![
            lot(advance, "2027-01-10", 70, RateClass::R5),
            lot(advance, "2027-01-10", 30, RateClass::R15),
            lot(later, "2027-02-10", 50, RateClass::R15),
        ];
        let taken = take_of(&mut lots, advance, Amount::from_int(40));
        assert_eq!(
            sums(&taken.parts),
            [Amount::from_int(30), Amount::from_int(10)]
        );
        assert_eq!(sums(&lots), [Amount::from_int(60), Amount::from_int(50)]);
    }

    /// Повернення 5 зняло з авансу 12, а зменшення — 10,8: 7 з авансу, 3,8 з іншої оплати року;
    /// торішньої й пізнішої оплат не зачеплено.
    #[test]
    fn a_correction_takes_what_a_refund_took_from_the_other_receipts_of_the_year() {
        let (advance, own, past) = (Id::new(), Id::new(), Id::new());
        let paid = "2027-03-20".parse().unwrap();
        let mut lots = vec![
            lot(past, "2026-12-10", 100, RateClass::R5),
            lot(own, "2027-03-10", 50, RateClass::R5),
            lot(advance, "2027-03-20", 120, RateClass::R5),
        ];
        take(&mut lots, Amount::from_int(50));
        put(&mut lots, lot(Id::new(), "2027-04-02", 30, RateClass::R5));
        let taken = take_corrected(&mut lots, (advance, paid), Amount::from_int(108));
        assert_eq!(
            sums(&taken.parts),
            [Amount::from_int(70), Amount::from_int(38)]
        );
        assert_eq!(taken.uncovered, Amount::ZERO);
        let left = [100, 12, 30].map(Amount::from_int);
        assert_eq!(sums(&lots), left);

        let more = take_corrected(&mut lots, (advance, paid), Amount::from_int(20));
        assert_eq!(more.uncovered, Amount::from_int(8));
        assert_eq!(sums(&lots), [100, 30].map(Amount::from_int));
    }

    #[test]
    fn a_receipt_is_put_in_the_order_of_days() {
        let (first, last) = (Id::new(), Id::new());
        let mut lots = vec![
            lot(first, "2027-01-10", 1, RateClass::R5),
            lot(last, "2027-02-10", 3, RateClass::R5),
        ];
        put(&mut lots, lot(first, "2027-01-10", 2, RateClass::R5));
        assert_eq!(
            sums(&lots),
            [
                Amount::from_int(1),
                Amount::from_int(2),
                Amount::from_int(3)
            ]
        );
    }
}
