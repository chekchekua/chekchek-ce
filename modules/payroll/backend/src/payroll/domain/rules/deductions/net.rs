//! What a deduction is counted from and its share: the net of the month, a part of the income after
//! its taxes, an alimony as a share of the earnings, a per cent of the base.

use module_sdk_ledger::kernel::KernelError;
use module_sdk_ledger::kernel::trace::{Calc, IntoReason, Source, Unit, Val};
use module_sdk_ledger::prelude::*;

use super::deduction_reasons as r;
#[cfg(doc)]
use super::deduction_reasons;
use super::{above_minimum, raised_to_minimum};
use crate::payroll::domain::rules::Hundred;

/// The net of the month, which is the base of the deductions (ч. 1 ст. 70 Закону № 1404-VIII: after
/// the taxes, including the taxes of the separate documents of the month):
/// `accrued − (pdfo + militaryLevy)`, with the zero parts left out.
pub fn net_t(c: &mut Calc, accrued: &Val, taxes: &[Val]) -> Val {
    let taxes = taxes_sum_t(c, taxes);
    c.sub_nonzero(accrued, &taxes)
}

/// The taxes withheld from the month's wages: the sum of the non-zero parts (one part gives the
/// part itself, none gives zero).
pub fn taxes_sum_t(c: &mut Calc, taxes: &[Val]) -> Val {
    let taxes: Vec<Val> = taxes.iter().filter(|t| !t.is_zero()).cloned().collect();
    match taxes.as_slice() {
        [] => c.amount("zero", Amount::ZERO, Source::Constant),
        [one] => one.clone(),
        many => {
            let sum = c.sum(many);
            c.as_unit(sum, Unit::Money)
        }
    }
}

/// The alimony base after the taxes attributable to it (Перелік № 146): the month's taxes in the
/// proportion of the alimony base to the taxable income,
/// `alimonyBase − round2(taxes × min(alimonyBase, taxable) / taxable)`. Zero if there is no taxable
/// income or no alimony base.
pub fn alimony_net_t(c: &mut Calc, alimony_base: &Val, taxes: &Val, taxable: &Val) -> Val {
    part_after_taxes_t(
        c,
        alimony_base,
        taxes,
        taxable,
        r::ALIMONY_BASE_SHARE_OF_TAXES,
    )
}

/// A part of the income after the taxes attributable to it:
/// `part − round2(taxes × min(part, whole) / whole)` with `reason`; zero if there is no whole or no
/// part. This gives the alimony base ([`alimony_net_t`]) and the after-tax earnings for the time
/// from the «Утримувати з» date of an order ([`deduction_reasons::DEDUCTION_BASE_FROM_START`]).
pub fn part_after_taxes_t(
    c: &mut Calc,
    part: &Val,
    taxes: &Val,
    whole: &Val,
    reason: impl IntoReason,
) -> Val {
    if !(whole.is_positive() && part.is_positive()) {
        return c.amount("zero", Amount::ZERO, Source::Constant);
    }
    let within = if whole.decimal() < part.decimal() {
        c.min(part, whole)
    } else {
        part.clone()
    };
    let t = c.mul(taxes, &within);
    let t = share_of_taxes(c, &t, whole);
    let t = c.money(&t);
    let v = c.sub(part, &t);
    c.because(v, reason)
}

/// An overflow of the amounts of a payroll: a panic, as of every operation of [`Calc`]
/// (`kernel::trace::calc`) — the amounts of a payroll are far below the range of a decimal.
#[expect(
    clippy::panic,
    reason = "an overflow of decimals panics in every operation of Calc; the amounts of a payroll do not reach it"
)]
pub(crate) fn overflow(e: &KernelError) -> ! {
    panic!("payroll: the amounts overflow: {e}")
}

/// `taxes × part / taxable` of [`alimony_net_t`].
#[expect(
    clippy::expect_used,
    reason = "the taxable income is positive (checked by the caller) and the part is not above \
              it, so the quotient is not above the taxes: no division by zero, no overflow"
)]
fn share_of_taxes(c: &mut Calc, taxes_by_part: &Val, taxable: &Val) -> Val {
    c.div(taxes_by_part, taxable)
        .expect("the taxable income is positive")
}

/// The share of the base that a deduction takes: the common fraction set by the court (ст. 183 СК)
/// or the percentage of the order as a coefficient.
pub enum Portion<'a> {
    /// The field «Частка», `module_sdk_ledger::kernel::Fraction`, with its numerator and
    /// denominator. The base is multiplied by the numerator and divided by the denominator; the
    /// fraction itself is never rounded (1/3 has no finite decimal).
    Fraction { num: &'a Val, den: &'a Val },
    /// A coefficient with a finite decimal (the percent of the order ÷ 100).
    Coef(&'a Val),
}

/// `base × num ÷ den` of [`Portion::Fraction`].
#[expect(
    clippy::expect_used,
    reason = "the denominator of a `module_sdk_ledger::kernel::Fraction` is never zero (0 < num ≤ den)"
)]
fn by_fraction(c: &mut Calc, base: &Val, num: &Val, den: &Val) -> Val {
    let v = c.mul(base, num);
    c.div(&v, den)
        .expect("the denominator of a fraction is not zero")
}

/// Alimony as a share of the base (ст. 183 СК): `round2(base × num / den)` (rounded once, as an
/// amount) or `round2(base × coefficient)`, and not less than the guaranteed minimum `minimum` if
/// the decision says so (абз. 2 ч. 2 ст. 182 СК). Returns `(the amount, raised to the minimum)`.
pub fn alimony_share_t(
    c: &mut Calc,
    base: &Val,
    share: Portion<'_>,
    minimum: Option<&Val>,
) -> (Val, bool) {
    let v = match share {
        Portion::Fraction { num, den } => by_fraction(c, base, num, den),
        Portion::Coef(k) => c.mul(base, k),
    };
    let v = c.money(&v);
    let v = match minimum {
        Some(min) if min.decimal() > v.decimal() => {
            let m = c.max(&v, min);
            let m = c.because(m, || raised_to_minimum(&v, min));
            return (m, true);
        }
        Some(min) => {
            c.note(|| above_minimum(&v, min));
            v
        }
        None => v,
    };
    (v, false)
}

/// `round2(base × percent / 100)`: the trade union dues, a percentage deduction.
pub fn percent_of_t(c: &mut Calc, base: &Val, percent: &Val) -> Val {
    let hundred = Hundred::new(c, "hundred", Unit::Coef);
    let v = c.mul(base, percent);
    let v = hundred.divide(c, &v);
    c.money(&v)
}
