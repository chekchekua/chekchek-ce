//! Loans in the purposes of statement lines: whether a line is money of a loan and on which side the
//! organization is. The contract is found by [`super::contracts`].
//!
//! Granting a loan and returning it is no supply (ПКУ пп. 196.1.5), so such a line must not become a
//! payment of a customer, which would book a VAT liability on an advance (пп. «а» п. 187.1). The
//! purpose names the operation (Закон № 996-XIV ст. 9 ч. 1), whatever contracts of sale the party
//! has too:
//!
//! | | the purpose returns the loan | names its interest | otherwise |
//! |---|---|---|---|
//! | money in | повернення виданої позики | відсотки отримані | отримання позики |
//! | money out | погашення отриманої позики | the same | видача позики |
//!
//! A «кредит» may be goods sold on credit, so its return to the organization and its granting are
//! recognized only under a contract with financial terms.

use std::sync::LazyLock;

use regex::Regex;

use crate::model::ops::{Direction, Op};

/// A constant pattern of the module.
#[expect(
    clippy::expect_used,
    reason = "a constant pattern: a mistake in it fails every test of the module"
)]
pub(super) fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("valid regex")
}

/// «Кредит» and its words («кредитна лінія»), but not «кредитор» and «кредиторська заборгованість»: a
/// debt to a supplier.
static CREDIT: LazyLock<Regex> = LazyLock::new(|| pattern(r"\bкредит(?:[^о]|о[^р]|$)"));
/// A loan by another name than [`CREDIT`]. «Безповоротна допомога» is a gift, «товарний кредит» is a
/// sale, a «кредит-нота» corrects one.
static LOAN: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"\bпозик|\bпозич|(?:\bповоротн\p{L}*\s+)?\bфінансов\p{L}*\s+допомог")
});
static NOT_A_LOAN: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"\bбезповоротн|\bтоварн\p{L}*\s+кредит|\bкредит\p{L}*[-–\s]+нот(?:а|и|і|у|ою)?\b")
});
/// The words that name a loan and nothing else.
static SURELY_LOAN: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\bпозик|\bпозич|\bповоротн\p{L}*\s+фінансов\p{L}*\s+допомог"));
/// «Повернення (частини процентної) позики», «погашення тіла кредиту»; not «позика з поверненням».
static RETURNED: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"\b(?:поверн|погаш)\p{L}*\s+(?:\p{L}+\s+){0,3}(?:позик|позич|кредит|допомог)")
});
/// The interest as what is paid: not «процентна позика», not «під 12 процентів».
pub(super) static INTEREST: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"(?:^|[^\d\s%]\s+|[,;:.]\s*)(?:відсотк(?:и|ів)|процент(?:и|ів))(?:$|[^\p{L}])")
});

/// The operation with a loan that the purpose (in lower case) of money in the direction `dir`
/// names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LoanLine {
    pub op: Op,
    /// The words leave no doubt without a contract with financial terms.
    pub sure: bool,
}

/// Reads the purpose of a line; `None` if it does not speak of a loan.
pub(super) fn loan_line(purpose: &str, dir: Direction) -> Option<LoanLine> {
    let credit = CREDIT.is_match(purpose);
    if !(credit || LOAN.is_match(purpose)) || NOT_A_LOAN.is_match(purpose) {
        return None;
    }
    let sure = SURELY_LOAN.is_match(purpose);
    let (returned, interest) = (RETURNED.is_match(purpose), INTEREST.is_match(purpose));
    Some(match dir {
        Direction::In if returned => LoanLine {
            op: Op::LoanCollection,
            sure,
        },
        Direction::In if interest => LoanLine {
            op: Op::InterestReceived,
            sure,
        },
        // «Кредит» credited to the account is a loan received, as before.
        Direction::In => LoanLine {
            op: Op::Loan,
            sure: sure || credit,
        },
        Direction::Out if returned => LoanLine {
            op: Op::LoanRepayment,
            sure: sure || credit,
        },
        // Without the terms of the contract the interest cannot be told from the principal.
        Direction::Out if interest => LoanLine {
            op: Op::LoanRepayment,
            sure: false,
        },
        Direction::Out => LoanLine {
            op: Op::LoanIssue,
            sure,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_operation_of_a_loan_line() {
        use Direction::{In, Out};
        for (purpose, dir, expected) in [
            (
                "видача поворотної процентної позики згідно з договором № п-1",
                Out,
                Some((Op::LoanIssue, true)),
            ),
            (
                "повернення позики згідно з договором позики № п-1",
                In,
                Some((Op::LoanCollection, true)),
            ),
            (
                "повернення частини процентної позики",
                In,
                Some((Op::LoanCollection, true)),
            ),
            (
                "сплата відсотків за позикою згідно з договором позики № п-1",
                In,
                Some((Op::InterestReceived, true)),
            ),
            (
                "надання позики під 12 процентів річних",
                In,
                Some((Op::Loan, true)),
            ),
            (
                "надання позики з поверненням до 01.12.2026",
                In,
                Some((Op::Loan, true)),
            ),
            (
                "зарахування кредиту за договором № 5",
                In,
                Some((Op::Loan, true)),
            ),
            (
                "погашення кредиту за договором № 5",
                Out,
                Some((Op::LoanRepayment, true)),
            ),
            (
                "погашення тіла кредиту",
                Out,
                Some((Op::LoanRepayment, true)),
            ),
            (
                "відсотки за кредитом",
                Out,
                Some((Op::LoanRepayment, false)),
            ),
            (
                "погашення кредиту за товар",
                In,
                Some((Op::LoanCollection, false)),
            ),
            (
                "повернення поворотної фінансової допомоги",
                In,
                Some((Op::LoanCollection, true)),
            ),
            // A debt to a creditor and a credit note are of the goods, whatever else the line says.
            (
                "погашення кредиторської заборгованості за товар зг. акта звірки, у т.ч. пдв 20%",
                Out,
                None,
            ),
            ("оплата кредиторської заборгованості", In, None),
            ("повернення коштів по кредит-ноті № 5", Out, None),
            ("оплата зг. кредит-ноти № 5", In, None),
            (
                "погашення кредиту, нотаріально посвідчений договір № 5",
                Out,
                Some((Op::LoanRepayment, true)),
            ),
            (
                "погашення кредиторської заборгованості за договором позики № п-1",
                Out,
                Some((Op::LoanRepayment, true)),
            ),
            (
                "погашення кредитної заборгованості за договором № 5",
                Out,
                Some((Op::LoanRepayment, true)),
            ),
            ("безповоротна фінансова допомога", In, None),
            ("оплата за товарним кредитом", In, None),
            ("оплата за товар, договір № 7", In, None),
        ] {
            assert_eq!(
                loan_line(purpose, dir).map(|l| (l.op, l.sure)),
                expected,
                "{purpose}"
            );
        }
    }
}
