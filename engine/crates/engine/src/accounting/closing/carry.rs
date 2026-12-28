//! The difference of a closed month that lands in the next one.
//!
//! A month that an update of the program leaves as it was closed ([`super::left`]) keeps the
//! entries of the former calculation. A closing step that computes its month by itself never comes
//! back to them. A step that computes a running total and takes off what the books already have
//! puts the difference into the first month it closes, by itself; a step that takes off the total
//! recomputed for the earlier months does so by a separate entry ([`kept_by_month`]). Either way
//! the accountant reads in the closing, and in its preview, what part of the sum comes from which
//! month and why ([`landed`]).
//!
//! The difference of a running total is itself a running total: of the months left as they were,
//! the latest one that has the step holds all of it. A month that the step closed as the program
//! does now has already taken it.

use std::collections::BTreeMap;

use kernel::{Amount, Id, Period};

use super::fingerprint::Staleness;
use super::impact::EntryChange;
use super::left::{Found, UserNorms};
use super::orchestrator::{
    ClosingState, PeriodRow, any_trial, load_rows, staleness_of, stalenesses_of,
};
use crate::accounting::format::{amount, period_title};
use crate::accounting::invariants::notices::EngineClosingNotice;
use crate::ctx::ReadCtx;
use crate::error::Result;
use crate::notice::Notice;
use crate::platform::closing::{ClosingStep, Diagnostic, RunningTotal};

/// What the closed months keep of the former calculation of a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptDifference {
    /// The latest month that keeps it.
    pub month: Period,
    /// The entries that the month would have, against those it has.
    pub changes: Vec<EntryChange>,
}

impl KeptDifference {
    /// The part of the difference on the credit of `account` (less what is on its debit): what a
    /// settlement account of a liability lacks.
    pub fn credited(&self, account: &str) -> Amount {
        self.changes
            .iter()
            .map(|c| {
                if c.cr == account {
                    c.delta
                } else if c.dr == account {
                    -c.delta
                } else {
                    Amount::ZERO
                }
            })
            .sum()
    }
}

/// What the closed month `row` keeps of the former calculation of a step.
enum Keeps {
    /// The step gives the month the entries it has, or it was not at work there.
    Nothing,
    /// The month stays as it was closed, and closing it again does not pass: the program has not
    /// established the difference.
    Unknown,
    Difference(KeptDifference),
}

fn keeps(
    ctx: &ReadCtx<'_>,
    row: &PeriodRow,
    stale: &Staleness,
    user: &UserNorms,
    step: &str,
) -> Result<Keeps> {
    let steps = match super::left::left(ctx, row, stale, user)? {
        Some(Found::Other { steps }) => steps,
        Some(Found::Fails { .. }) => return Ok(Keeps::Unknown),
        None => return Ok(Keeps::Nothing),
    };
    Ok(match steps.into_iter().find(|s| s.code == step) {
        Some(s) => Keeps::Difference(KeptDifference {
            month: row.period,
            changes: s.changes,
        }),
        None => Keeps::Nothing,
    })
}

/// The difference that the closed month `month` keeps of step `step`. `None`: none, or the month is
/// open or waits for its check.
pub fn kept_by_month(
    ctx: &ReadCtx<'_>,
    org: &Id,
    step: &str,
    month: Period,
) -> Result<Option<KeptDifference>> {
    // Only a tried month can keep a difference; without one nothing is compared with the ledger.
    if !any_trial(ctx, org)? {
        return Ok(None);
    }
    let rows = load_rows(ctx, org)?;
    let Some(row) = rows
        .iter()
        .find(|r| r.period == month && r.state == ClosingState::Closed && r.trial.is_some())
    else {
        return Ok(None);
    };
    let user = super::after_update::user_norms(ctx)?;
    let stale = staleness_of(ctx, org, row)?;
    Ok(match keeps(ctx, row, &stale, &user, step)? {
        Keeps::Difference(d) => Some(d),
        Keeps::Nothing | Keeps::Unknown => None,
    })
}

/// The difference of the closed months before `period` that lands in it: the one of the latest
/// month that keeps it, unless a later month has taken it already. Only the months of the same year
/// with `year_only`.
fn latest(
    ctx: &ReadCtx<'_>,
    org: &Id,
    step: &str,
    period: Period,
    year_only: bool,
) -> Result<Option<KeptDifference>> {
    if !any_trial(ctx, org)? {
        return Ok(None);
    }
    let rows = load_rows(ctx, org)?;
    let earlier: Vec<&PeriodRow> = rows
        .iter()
        .filter(|r| {
            r.period < period
                && (!year_only || r.period.year() == period.year())
                && r.state == ClosingState::Closed
        })
        .collect();
    let stale = stalenesses_of(ctx, org, &earlier)?;
    let user = super::after_update::user_norms(ctx)?;
    for (row, stale) in earlier.iter().zip(&stale).rev() {
        match keeps(ctx, row, stale, &user, step)? {
            Keeps::Difference(d) => return Ok(Some(d)),
            Keeps::Unknown => return Ok(None),
            // The step posted here what it posts now: the difference is taken.
            Keeps::Nothing if row.posted_by(step) => return Ok(None),
            Keeps::Nothing => {}
        }
    }
    Ok(None)
}

/// What the step's entries of `period` hold of the earlier months, for the accountant: only a step
/// that takes a running total off the books.
pub(super) fn landed(
    ctx: &ReadCtx<'_>,
    org: &Id,
    step: &dyn ClosingStep,
    period: Period,
) -> Result<Option<Diagnostic>> {
    let year_only = match step.running_total(period) {
        RunningTotal::None => return Ok(None),
        RunningTotal::OfYear => true,
        RunningTotal::OfBooks => false,
    };
    let kept = latest(ctx, org, step.code(), period, year_only)?;
    Ok(kept
        .filter(|k| lands(&k.changes))
        .map(|k| notice(&k).into()))
}

/// Whether a difference is left on a balance account for a later month to take: the entries that
/// only move a sum between accounts of income and expenses (another activity of an exchange
/// difference) leave none.
fn lands(changes: &[EntryChange]) -> bool {
    let mut left: BTreeMap<&str, Amount> = BTreeMap::new();
    for c in changes {
        *left.entry(&c.dr).or_default() += c.delta;
        *left.entry(&c.cr).or_default() -= c.delta;
    }
    left.iter()
        .any(|(account, sum)| !account.starts_with(['7', '8', '9']) && !sum.is_zero())
}

/// «У проводках кроку є різниця за Березень 2027: Дт 981 Кт 641 +1 800,00».
fn notice(kept: &KeptDifference) -> Notice {
    let sums: Vec<String> = kept
        .changes
        .iter()
        .map(|c| {
            let sign = if c.delta > Amount::ZERO { "+" } else { "" };
            format!("Дт {} Кт {} {sign}{}", c.dr, c.cr, amount(c.delta))
        })
        .collect();
    Notice::new(
        EngineClosingNotice::EarlierMonthDifference,
        format!(
            "У проводках кроку є різниця за попередній місяць, {}: {}",
            period_title(kept.month),
            sums.join("; ")
        ),
    )
    .cause("Крок рахує наростаючим підсумком і віднімає те, що вже є в обліку. Після оновлення програми розрахунок того місяця інший, а сам місяць лишився закритим, тому різниця лягає сюди. Щоб вона лишилася у своєму місяці, перезакрийте його")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(dr: &str, cr: &str, delta: &str) -> EntryChange {
        let delta: Amount = delta.parse().expect("amount");
        EntryChange {
            dr: dr.into(),
            dr_name: String::new(),
            cr: cr.into(),
            cr_name: String::new(),
            before: Amount::ZERO,
            after: delta,
            delta,
        }
    }

    /// Only what stays on a balance account comes to a later month: a difference that changes its
    /// account of income alone is in the result of its own month.
    #[test]
    fn a_difference_lands_later_only_through_a_balance_account() {
        assert!(lands(&[change("312", "714", "100")]));
        assert!(lands(&[change("981", "641", "1800")]));
        assert!(!lands(&[
            change("362", "714", "-500"),
            change("362", "744", "500"),
        ]));
        assert!(!lands(&[]));
    }
}
