//! The accountant's own entries on 17 and 54, which the step `closing.deferred_tax` replaces by its
//! balance unless «Інші тимчасові різниці» cover them. The preview of December names them before
//! anything is posted.

use module_sdk_ledger::acc;
use module_sdk_ledger::closing::StepKind;
use module_sdk_ledger::closing::gl::{end_of, net_or_zero};
use module_sdk_ledger::gl::EntryQuery;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use super::{Balances, DeferredTaxStep, EQUITY_ACCOUNTS, applies, compute_deferred_tax, signed};
use crate::queries::tax_losses::december_closed;
use crate::rules::notices::ClosingNotice;

/// The accountant's own entries that the step replaces: those of the year, and what is left from the
/// year before.
pub(super) fn replaced(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    other: Balances,
) -> Result<Vec<Diagnostic>> {
    let year = Year::of(period.last_day());
    let last_year = match year.prev() {
        Some(last) => LastYear::of(ctx, org, last)?,
        None => LastYear::default(),
    };

    let mut out = Vec::new();
    let own = of_year(ctx, org, year)?;
    let uncovered = own.not_covered_by(other, last_year.other);
    if !uncovered.is_zero() {
        out.push(Diagnostic::from(Notice::new(
            ClosingNotice::DeferredTaxOwnEntriesReplaced,
            format!(
                "Ручні проводки {year} року на рахунках відстроченого податку закриття замінює своїм розрахунком: {}",
                uncovered.text()
            ),
        )));
    }
    if !last_year.excess.is_zero() {
        out.push(Diagnostic::from(Notice::new(
            ClosingNotice::DeferredTaxOpeningReplaced,
            format!(
                "На початок {year} року залишки відстроченого податку більші за розрахунок минулого року: {}. Закриття доводить їх до свого розрахунку",
                last_year.excess.text()
            ),
        )));
    }
    Ok(out)
}

/// The change of the balances of 17 and 54 in `year` by entries that are not of the step, of the
/// opening balances or of the operations on equity (the step counts those itself).
fn of_year(ctx: &ReadCtx<'_>, org: &Id, year: Year) -> Result<Balances> {
    Ok(Balances {
        asset: debited(ctx, org, year, acc::DEFERRED_TAX_ASSETS.code())?,
        liability: -debited(ctx, org, year, acc::DEFERRED_TAX_LIABILITIES.code())?,
    })
}

/// Debit less credit of `account` by the accountant's entries of `year`.
fn debited(ctx: &ReadCtx<'_>, org: &Id, year: Year, account: &str) -> Result<Amount> {
    let entries = ctx.gl_entries(&EntryQuery {
        org: Some(*org),
        from: Some(year.first_day()),
        to: Some(year.last_day()),
        account: Some(account.to_string()),
        exclude_sources: vec![DeferredTaxStep::CODE.to_string()],
        ..Default::default()
    })?;

    let counted = |corr: &str| {
        !corr.starts_with(acc::OPENING_BALANCES.code())
            && !EQUITY_ACCOUNTS.iter().any(|a| corr.starts_with(a))
    };
    let mut debited = Amount::ZERO;
    for e in entries.iter().map(|e| &e.entry) {
        if e.dr.starts_with(account) && counted(&e.cr) {
            debited += e.amount;
        }
        if e.cr.starts_with(account) && counted(&e.dr) {
            debited -= e.amount;
        }
    }
    Ok(debited)
}

/// What the last year left.
#[derive(Default)]
struct LastYear {
    /// «Інші тимчасові різниці» in force on its balance date.
    other: Balances,
    /// The balances above its required ones.
    excess: Balances,
}

impl LastYear {
    fn of(ctx: &ReadCtx<'_>, org: &Id, year: Year) -> Result<Self> {
        let december = Period::new(year.get(), 12).map_err(|e| Error::internal(e.to_string()))?;
        // The opening balances on 31 December are compared too: they may have an amount for a
        // difference that the program does not know. While the year is open, or if the books start
        // within the next one, there is no amount to compare with.
        let start = module_sdk_ledger::closing::accounting_start(ctx, org)?;
        let is_opening = start == Some(december.next().first_day());
        let known = is_opening || december_closed(ctx, org, year.get())?;
        if !known || !applies(ctx, org, december.last_day())? {
            return Ok(LastYear::default());
        }

        let c = compute_deferred_tax(ctx, org, december)?;
        let at = end_of(december);
        let asset = net_or_zero(ctx, org, acc::DEFERRED_TAX_ASSETS.code(), at)?;
        let liability = -net_or_zero(ctx, org, acc::DEFERRED_TAX_LIABILITIES.code(), at)?;
        let required = c.required();
        Ok(LastYear {
            other: Balances {
                asset: c.other.asset,
                liability: c.other.liability,
            },
            excess: Balances {
                asset: (asset - required.asset).max(Amount::ZERO),
                liability: (liability - required.liability).max(Amount::ZERO),
            },
        })
    }
}

impl Balances {
    /// The own entries that `other` («Інші тимчасові різниці» of the year) does not explain.
    fn not_covered_by(self, other: Balances, last_year: Balances) -> Balances {
        Balances {
            asset: uncovered(self.asset, other.asset, last_year.asset),
            liability: uncovered(self.liability, other.liability, last_year.liability),
        }
    }

    fn is_zero(self) -> bool {
        self.asset.is_zero() && self.liability.is_zero()
    }

    /// «рахунок 17 — +450,00 грн, рахунок 54 — +90,00 грн».
    fn text(self) -> String {
        [
            (acc::DEFERRED_TAX_ASSETS.code(), self.asset),
            (acc::DEFERRED_TAX_LIABILITIES.code(), self.liability),
        ]
        .into_iter()
        .filter(|(_, amount)| !amount.is_zero())
        .map(|(account, amount)| format!("рахунок {account} — {}", signed(amount)))
        .collect::<Vec<_>>()
        .join(", ")
    }
}

/// The part of the own entries beyond the entered amounts: an increase is explained by the amount in
/// force, a decrease by the fall of that amount since the last year.
fn uncovered(own: Amount, other: Amount, last_year: Amount) -> Amount {
    if own.is_positive() {
        (own - other.max(Amount::ZERO)).max(Amount::ZERO)
    } else {
        (own - (other - last_year).min(Amount::ZERO)).min(Amount::ZERO)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entered_amounts_explain_own_entries() {
        let a = |s: &str| -> Amount { s.parse().unwrap() };
        assert_eq!(uncovered(a("450"), a("450"), a("0")), a("0"));
        assert_eq!(uncovered(a("450"), a("0"), a("0")), a("450"));
        assert_eq!(uncovered(a("3690"), a("450"), a("0")), a("3240"));
        // The difference is reversed: the amount falls from 450 to zero.
        assert_eq!(uncovered(a("-450"), a("0"), a("450")), a("0"));
        assert_eq!(uncovered(a("-450"), a("0"), a("0")), a("-450"));
    }
}
