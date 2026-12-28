//! The amount to pay of a tax return. «Платник податків зобов'язаний самостійно сплатити суму
//! податкового зобов'язання, зазначену у поданій ним податковій декларації» (п. 57.1 ПКУ): what is
//! due for a period is the amount on the return, not the balance of the account of the tax. So the
//! reporting calendar and everything after it take a [`DeclaredAmount`], and only this module
//! creates one.

use engine::{ReadCtx, Result};
use kernel::{Amount, Id};

use crate::package::{FormPackage, TaxPayment};
use crate::period::ReportPeriod;

/// The amount to pay that a return declares for its period, and the negative value it carries into
/// the next one. Only [`DeclaredAmount::of_return`] and [`DeclaredAmount::before_the_first`] create
/// it.
///
/// ```compile_fail,E0451
/// // no amount to pay outside the rule of the return (its fields are private)
/// let a = regforms::declared::DeclaredAmount {
///     to_pay: kernel::Amount::ZERO,
///     carried: kernel::Amount::ZERO,
/// };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeclaredAmount {
    /// Never negative.
    to_pay: Amount,
    /// Never positive.
    carried: Amount,
}

/// The return of an organization for a period, and the tax it declares.
pub(crate) struct TaxReturn<'a> {
    pub org: &'a Id,
    pub package: &'a FormPackage,
    pub period: &'a ReportPeriod,
    pub pay: &'a TaxPayment,
    /// The period has ended, so the return can be made.
    pub ended: bool,
}

impl DeclaredAmount {
    /// What the return `of` declares, given the net accrual of the books for its period and the
    /// negative value `carried` from the return before it.
    ///
    /// The net is made of the rounded lines of the return when the form tells it (VAT,
    /// [`TaxPayment::declared`]; a period not ended yet has no return), else it is the accrual as
    /// the form rounds it (the profit tax). The carried negative is of a return already.
    pub(crate) fn of_return(
        ctx: &ReadCtx<'_>,
        of: &TaxReturn<'_>,
        books: Amount,
        carried: Amount,
    ) -> Result<Self> {
        let by_lines = if of.ended && !books.is_zero() {
            of.package
                .declared_net(ctx, of.org, of.period, of.pay, books)?
        } else {
            None
        };
        let net = match by_lines {
            Some(net) => net,
            None => as_rounded(of.pay, books),
        };
        Ok(Self::split(net + carried))
    }

    /// What was accrued before the first return of a series (the opening balance, the periods of a
    /// form not registered).
    pub(crate) fn before_the_first(pay: &TaxPayment, books: Amount) -> Self {
        Self::split(as_rounded(pay, books))
    }

    fn split(net: Amount) -> Self {
        DeclaredAmount {
            to_pay: net.max_of(Amount::ZERO),
            carried: net.min_of(Amount::ZERO),
        }
    }

    pub fn to_pay(self) -> Amount {
        self.to_pay
    }

    /// The negative value (a tax credit above the liabilities) that goes into the next period.
    pub fn carried(self) -> Amount {
        self.carried
    }
}

/// The accrual `books` as the form states it ([`TaxPayment::whole_hryvnias`]): rounded to whole
/// hryvnias, half away from zero (`crate::round_uah`; Порядок № 21 розд. III п. 4 for VAT), or
/// unchanged. The kopecks that the return rounds off are neither a debt of the period nor, once
/// payments are allocated in last-day order, a payment toward the next one (which would otherwise
/// show «сплачено 0,08»).
fn as_rounded(pay: &TaxPayment, books: Amount) -> Amount {
    if pay.whole_hryvnias {
        Amount::new(crate::round_uah(books.decimal()))
    } else {
        books
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::PayTerm;
    use engine::kinds::Tax;

    fn a(s: &str) -> Amount {
        Amount::new(s.parse().unwrap())
    }

    const WHOLE: TaxPayment = TaxPayment {
        tax: Tax::VAT,
        term: PayTerm::AfterFiling,
        whole_hryvnias: true,
        declared: None,
        moved: None,
        by_months: false,
    };

    /// The VAT of the demo «Приклад Софт»: 23 422,40 → 23 422, 23 443,52 → 23 444, half away from
    /// zero both ways; the payroll return keeps the kopecks.
    #[test]
    fn a_return_in_whole_hryvnias_declares_the_rounded_accrual() {
        let kopecks = TaxPayment {
            whole_hryvnias: false,
            ..WHOLE
        };
        assert_eq!(as_rounded(&WHOLE, a("23422.40")), a("23422"));
        assert_eq!(as_rounded(&WHOLE, a("23443.52")), a("23444"));
        assert_eq!(as_rounded(&WHOLE, a("0.50")), a("1"));
        assert_eq!(as_rounded(&WHOLE, a("-0.50")), a("-1"));
        assert_eq!(as_rounded(&kopecks, a("180.45")), a("180.45"));
    }

    #[test]
    fn a_negative_value_is_carried_and_never_paid() {
        let owed = DeclaredAmount::before_the_first(&WHOLE, a("100.40"));
        assert_eq!((owed.to_pay(), owed.carried()), (a("100"), Amount::ZERO));
        let credit = DeclaredAmount::before_the_first(&WHOLE, a("-100.50"));
        assert_eq!(
            (credit.to_pay(), credit.carried()),
            (Amount::ZERO, a("-101"))
        );
    }
}
