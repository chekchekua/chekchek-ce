//! Alimony as a share of the earnings: the share an order sets ([`share_of`], [`OrderShare`]) and
//! the guaranteed minimum for the children (ст. 182, 183 СК).

use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::kernel::trace::{Calc, Cell, Source, TraceTable, Unit, Val};
use module_sdk_ledger::prelude::*;
use rust_decimal_macros::dec;

use super::DeductionOrder;
use crate::hr::age_on;
use crate::payroll::domain::rules;
use crate::payroll::model::norms;

/// The subsistence minimum for a child of that age on a date (ст. 182 ч. 2 СК), with its sources;
/// `None` if the child is not a minor on that date.
pub(super) fn child_minimum(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    birth: chrono::NaiveDate,
    on: chrono::NaiveDate,
) -> Result<Option<ChildMinimum>> {
    let age = age_on(birth, on);
    // A child till the age of majority (ст. 6, 180 СК): the norm `payroll.alimony_child_age`.
    let majority = i64::from(norms::ALIMONY_CHILD_AGE.on(ctx, on)?);
    if !(0..majority).contains(&i64::from(age)) {
        return Ok(None);
    }
    // ч. 2 ст. 1 Закону № 966-XIV: «дітей віком до 6 років; дітей віком від 6 до 18 років»
    let split = norms::SUBSISTENCE_CHILD_AGE_SPLIT.on(ctx, on)?;
    let key = if i64::from(age) < i64::from(split) {
        norms::SUBSISTENCE_MIN_CHILD_0_6
    } else {
        norms::SUBSISTENCE_MIN_CHILD_6_18
    };
    let pm = key.on(ctx, on)?;
    // абз. 2 ч. 2 ст. 182 СК: the share of the subsistence minimum in force on the date
    let (share, share_source) = norms::sourced_on(ctx, norms::ALIMONY_MIN_SHARE_OF_PM, on)?;
    Ok(Some(ChildMinimum {
        birth,
        age,
        pm,
        pm_source: norms::source(ctx, key, on),
        share: share.value(),
        share_source,
    }))
}

/// The guaranteed minimum of alimony for one child ([`child_minimum`]).
pub(super) struct ChildMinimum {
    birth: chrono::NaiveDate,
    age: i32,
    pm: Amount,
    pm_source: Source,
    share: Decimal,
    share_source: Source,
}

/// The guaranteed minimum of alimony for the children of an order (абз. 2 ч. 2 ст. 182 СК):
/// `round2(pm × share)` summed over each minor child, with the trace table `children`.
pub(super) fn alimony_minimum_t(c: &mut Calc, children: &[ChildMinimum]) -> Val {
    if c.is_on() {
        c.table(|| {
            let mut t = TraceTable::new("children")
                .column("birthDate", Unit::Date)
                .column("age", Unit::Count)
                .column("subsistenceMin", Unit::Money)
                .column("minimum", Unit::Money);
            for ch in children {
                t.push_row([
                    Cell::from(ch.birth),
                    Cell::from(ch.age),
                    Cell::from(ch.pm),
                    Cell::from(ch.pm.mul_dec(ch.share)),
                ]);
            }
            t
        });
    }
    let parts: Vec<Val> = children
        .iter()
        .map(|ch| {
            let pm = c.amount("childSubsistenceMin", ch.pm, || ch.pm_source.clone());
            let share = c.rate("minShare", ch.share, || ch.share_source.clone());
            let v = c.mul(&pm, &share);
            c.money(&v)
        })
        .collect();
    match parts.as_slice() {
        [] => c.amount("zero", Amount::ZERO, Source::Constant),
        [one] => one.clone(),
        many => {
            let s = c.sum(many);
            c.as_unit(s, Unit::Money)
        }
    }
}

/// The share of an order in a share of the earnings: the field «Частка» (a common fraction), or
/// the percent of the order as the share.
#[derive(Debug, Clone, Copy)]
pub(crate) enum OrderShare {
    Fraction(module_sdk_ledger::kernel::Fraction),
    Percent(module_sdk_ledger::kernel::Percent),
}

/// The share of an order for alimony as a share; a missing share is an error (ч. 1 ст. 183 СК: the
/// court sets it, the law has no share «by default»).
pub(crate) fn share_of(o: &DeductionOrder) -> Result<OrderShare> {
    match (o.share, o.percent) {
        (Some(f), _) => Ok(OrderShare::Fraction(f)),
        (None, Some(p)) => Ok(OrderShare::Percent(Percent::new(p.value()))),
        (None, None) => Err(Error::business(format!(
            "Утримання № {} від {}: аліменти часткою — у документі не вказано ні частки, ні відсотка заробітку (ч. 1 ст. 183 СК)",
            o.number,
            module_sdk_ledger::kernel::format_date_ua(o.date)
        ))),
    }
}

impl OrderShare {
    /// The share for the accountant: `1/3`, `30 %`.
    pub(crate) fn text(self) -> String {
        match self {
            OrderShare::Fraction(f) => f.format_ua(),
            OrderShare::Percent(p) => p.format_ua(),
        }
    }

    /// The alimony share of `base` ([`rules::alimony_share_t`]): for a fraction, the base × its
    /// numerator ÷ its denominator with one rounding; for a percent, ÷ 100.
    pub(crate) fn alimony_t(
        self,
        cd: &mut Calc,
        o: &DeductionOrder,
        base: &Val,
        minimum: Option<&Val>,
    ) -> Result<(Val, bool)> {
        Ok(match self {
            OrderShare::Fraction(f) => {
                let num = cd.coef("shareNumerator", f.num().into(), || o.source_doc());
                let den = cd.coef("shareDenominator", f.den().into(), || o.source_doc());
                rules::alimony_share_t(
                    cd,
                    base,
                    rules::Portion::Fraction {
                        num: &num,
                        den: &den,
                    },
                    minimum,
                )
            }
            // Uses the percent of the document as the share: percent / 100.
            OrderShare::Percent(p) => {
                let pct = cd.percent("percent", p.value(), || o.source("percent"));
                let hundred = cd.constant("hundred", dec!(100), Unit::Coef);
                let v = cd.div(&pct, &hundred).ok_or_else(|| {
                    Error::internal("аліменти: відсоток не ділиться на 100".to_string())
                })?;
                let k = cd.as_unit(v, Unit::Coef);
                rules::alimony_share_t(cd, base, rules::Portion::Coef(&k), minimum)
            }
        })
    }
}
