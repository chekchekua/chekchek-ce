//! The money of a Z-report by its lines: how much of every line came in cash, by card and by the
//! other form of payment. The Z-report gives the totals of the forms and the sums of the rows
//! apart, so the share of a form in a row is computed once, for the entries and for
//! `retail.sales` alike.

use module_sdk_ledger::prelude::*;

use crate::documents::retail_sales_report::lines::{
    LineKind, Payments, ZLine, day_payments, is_split,
};
use crate::documents::retail_sales_report::meta::Pay;

/// The money of one line by the forms of payment.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct LineMoney {
    cash: Amount,
    card: Amount,
    other: Amount,
    /// The share of the rounding of the cash down (Постанова НБУ № 25 п. 4, 4-1): the part of the
    /// line that was neither received (a sale — 949) nor paid out (a return — 719). The rounding up
    /// is no part of a line (`Payments::rounded_up`).
    pub(super) rounded_off: Amount,
}

impl LineMoney {
    /// What was received (paid out for a return) in the form.
    pub(super) fn paid(&self, pay: Pay) -> Amount {
        match pay {
            Pay::Cash => self.cash,
            Pay::Card => self.card,
            Pay::Other => self.other,
        }
    }

    /// The revenue of the line (the deduction of a return): the sum of the check before the
    /// rounding of the cash, which is no discount.
    pub(super) fn revenue(&self) -> Amount {
        self.cash + self.card + self.other + self.rounded_off
    }

    /// A return is paid out in one form.
    fn of_return(line: &ZLine, rounded_off: Amount) -> LineMoney {
        let paid = line.amount.amount() - rounded_off;
        let mut money = LineMoney {
            rounded_off,
            ..LineMoney::default()
        };
        match line.pay {
            Pay::Cash => money.cash = paid,
            Pay::Card => money.card = paid,
            Pay::Other => money.other = paid,
        }
        money
    }
}

/// The money of every line, in the order of `lines`: from the day of its checks for a split report,
/// and from the header otherwise.
pub(super) fn money_of_lines(doc: &Document, lines: &[ZLine]) -> Result<Vec<LineMoney>> {
    let split = is_split(doc);
    let mut money = vec![LineMoney::default(); lines.len()];
    for (day, payments) in day_payments(doc)? {
        let (sales, returns): (Vec<usize>, Vec<usize>) = (0..lines.len())
            .filter(|&i| !split || lines[i].day == day)
            .partition(|&i| lines[i].kind == LineKind::Sale);

        let amounts: Vec<Amount> = sales.iter().map(|&i| lines[i].amount.amount()).collect();
        for (&i, share) in sales.iter().zip(money_of_sales(&payments, &amounts)?) {
            money[i] = share;
        }

        let in_cash = |&i: &usize| match lines[i].pay {
            Pay::Cash => lines[i].amount.amount(),
            Pay::Card | Pay::Other => Amount::ZERO,
        };
        let cash: Vec<Amount> = returns.iter().map(in_cash).collect();
        let (_, not_paid_out) = payments.rounded_off();
        for (&i, share) in returns.iter().zip(share_of(not_paid_out, &cash)?) {
            money[i] = LineMoney::of_return(&lines[i], share);
        }
    }
    Ok(money)
}

/// The payments of the sales by the rows `amounts`. Both ways to the kopeck: the forms of a row add
/// up to the row (its revenue) and the rows of a form to the form (its money). Every form shared
/// alone by the largest remainder keeps only the second.
fn money_of_sales(payments: &Payments, amounts: &[Amount]) -> Result<Vec<LineMoney>> {
    let forms = [
        // The cash before the rounding: the revenue of the rows.
        payments.sales_cash - payments.sales_rounding,
        payments.sales_card,
        payments.sales_other,
    ];
    let table = Amount::allocate_table(&forms, amounts)?;
    let [cash, card, other] = table.as_slice() else {
        return Err(Error::internal("розподіл оплат Z-звіту: форм не три"));
    };

    // The rounding down, taken off the cash of the rows.
    let (not_received, _) = payments.rounded_off();
    let rounded_off = share_of(not_received, amounts)?;
    Ok((0..amounts.len())
        .map(|i| LineMoney {
            cash: cash[i] - rounded_off[i],
            card: card[i],
            other: other[i],
            rounded_off: rounded_off[i],
        })
        .collect())
}

/// `total` in proportion to `weights`; without weights there is nothing to share.
fn share_of(total: Amount, weights: &[Amount]) -> Result<Vec<Amount>> {
    let weights: Vec<_> = weights.iter().map(|weight| weight.decimal()).collect();
    if weights.iter().all(|weight| weight.is_zero()) {
        return Ok(vec![Amount::ZERO; weights.len()]);
    }
    Ok(Amount::allocate(total, &weights)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use proptest::prelude::*;

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn sold(cash: &str, card: &str, other: &str) -> Payments {
        Payments {
            sales_cash: a(cash),
            sales_card: a(card),
            sales_other: a(other),
            ..Payments::default()
        }
    }

    fn cells(money: &[LineMoney]) -> Vec<[Amount; 3]> {
        money.iter().map(|m| [m.cash, m.card, m.other]).collect()
    }

    /// The exact shares of the card are 14 290,2205, 3 175,6046 and 984,1750: alone they round to
    /// 3 175,60 and 984,18, and the rows would come to 4 839,99 and 1 500,01.
    #[test]
    fn three_forms_keep_the_rows_and_the_forms() {
        let rows = [a("21780"), a("4840"), a("1500")];
        let money = money_of_sales(&sold("6730", "18450", "2940"), &rows).unwrap();
        assert_eq!(
            cells(&money),
            vec![
                [a("5212.64"), a("14290.22"), a("2277.14")],
                [a("1158.36"), a("3175.61"), a("506.03")],
                [a("359.00"), a("984.17"), a("156.83")],
            ]
        );
    }

    /// Cash 7 200 and card 4 800 by the rows 7 000 and 5 000.
    #[test]
    fn two_forms_by_the_rows() {
        let money = money_of_sales(&sold("7200", "4800", "0"), &[a("7000"), a("5000")]).unwrap();
        assert_eq!(
            cells(&money),
            vec![
                [a("4200"), a("2800"), Amount::ZERO],
                [a("3000"), a("2000"), Amount::ZERO],
            ]
        );
    }

    /// Rows that do not add up to the payments are refused, not booked with a difference.
    #[test]
    fn rows_without_their_payments_are_an_error() {
        assert!(money_of_sales(&sold("100", "0", "0"), &[a("90")]).is_err());
    }

    proptest! {
        /// For any rows and any split of their sum between the forms, with the cash rounded up or
        /// down: a row is worth its forms, and a form its rows.
        #[test]
        fn the_forms_and_the_rows_agree_to_the_kopeck(
            rows in proptest::collection::vec(1i64..3_000_000, 1..15),
            cuts in (0u64..=1000, 0u64..=1000),
            rounding in -50i64..=50,
        ) {
            let total: i64 = rows.iter().sum();
            let part = |of: i64, per_mille: u64| -> i64 {
                i64::try_from(i128::from(of) * i128::from(per_mille) / 1000).unwrap()
            };
            let cash_due = part(total, cuts.0);
            let card = part(total - cash_due, cuts.1);
            // Only cash is rounded, and some of it is received.
            let rounding = if cash_due + rounding > 0 { rounding } else { 0 };
            let kop = Amount::from_scaled;
            let payments = Payments {
                sales_cash: kop(cash_due + rounding),
                sales_card: kop(card),
                sales_other: kop(total - cash_due - card),
                sales_rounding: kop(rounding),
                ..Payments::default()
            };
            let amounts: Vec<Amount> = rows.iter().map(|&row| kop(row)).collect();

            let money = money_of_sales(&payments, &amounts).unwrap();

            for (share, amount) in money.iter().zip(&amounts) {
                prop_assert_eq!(share.revenue(), *amount);
                for part in [share.cash + share.rounded_off, share.card, share.other] {
                    prop_assert!(!part.is_negative());
                }
            }
            let sum = |of: fn(&LineMoney) -> Amount| -> Amount { money.iter().map(of).sum() };
            let (received_over, _) = payments.rounded_up();
            prop_assert_eq!(sum(|m| m.cash), payments.sales_cash - received_over);
            prop_assert_eq!(sum(|m| m.card), payments.sales_card);
            prop_assert_eq!(sum(|m| m.other), payments.sales_other);
            prop_assert_eq!(sum(|m| m.rounded_off), payments.rounded_off().0);
        }
    }
}
