//! A closed month that an update of the program leaves as it is.
//!
//! A release corrects a closing step or a value of a built-in norm. The trial re-closing
//! ([`super::trial`]) then says what closing the month again would give:
//!
//! * the same rows: the month is current again, and nothing is shown;
//! * other rows, or a closing that does not pass: **the month stays closed as it was**. The screen
//!   and the review say what the update changed and by how much the entries would differ
//!   ([`Found`], [`note`]); the accountant may close the month again and does not have to.
//!
//! Such a month holds nothing up ([`Standing::Left`]): the next months close, and the statements
//! are approved on its entries. A month whose data the accountant changed, or whose norm has a
//! version of the accountant, is another matter ([`Standing::Stale`]): it is closed again first.
//!
//! The record of a trial answers only for the program it was tried by: the next release that
//! changes a step or a norm of the month has the month tried again.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use kernel::Amount;
use serde::{Deserialize, Serialize};

use super::fingerprint::Staleness;
use super::impact::{EntryChange, StepImpact};
use super::orchestrator::{MonthNote, PeriodRow};
use crate::accounting::format::amount;
use crate::ctx::ReadCtx;
use crate::error::Result;

/// What the trial re-closing of a month found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Found {
    /// The closing passes with other rows. `steps`: the entries that change; empty if only the
    /// registers or the analytics of the closing do.
    Other { steps: Vec<StepImpact> },
    /// The closing does not pass: why.
    Fails { why: String },
}

/// What a closed month is for the months and the statements that rest on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Standing {
    /// Nothing it was closed by has changed.
    Current,
    /// Only an update of the program changed what closes it, and the program has tried it: it
    /// stays as it was closed.
    Left,
    /// It «потребує перезакриття»: the accountant changed it, or the program has not tried it yet.
    Stale,
}

/// The norms that have a version of the accountant, by code, with the earliest «діє з».
pub(crate) type UserNorms = BTreeMap<String, NaiveDate>;

/// Whether an update of the program alone made the month of `stale` other than it was closed.
pub(crate) fn by_the_program(stale: &Staleness, user: &UserNorms, period: kernel::Period) -> bool {
    !stale.inputs
        && !stale.regulated_current()
        && super::after_update::user_change(stale, user, period).is_none()
}

/// What the program found about the closed month `row`, if it leaves the month as it is.
pub(crate) fn left(
    ctx: &ReadCtx<'_>,
    row: &PeriodRow,
    stale: &Staleness,
    user: &UserNorms,
) -> Result<Option<Found>> {
    if !by_the_program(stale, user, row.period) {
        return Ok(None);
    }
    super::trial::found(ctx, row, stale)
}

/// The [`Standing`] of each closed month of `rows` by what changed in it (`stale`, in the same
/// order).
pub(crate) fn standings(
    ctx: &ReadCtx<'_>,
    rows: &[&PeriodRow],
    stale: &[Staleness],
) -> Result<Vec<Standing>> {
    let mut user = None;
    let mut out = Vec::with_capacity(rows.len());
    for (row, stale) in rows.iter().zip(stale) {
        if stale.is_current() {
            out.push(Standing::Current);
            continue;
        }
        let user = match &user {
            Some(read) => read,
            None => user.insert(super::after_update::user_norms(ctx)?),
        };
        out.push(match left(ctx, row, stale, user)? {
            Some(_) => Standing::Left,
            None => Standing::Stale,
        });
    }
    Ok(out)
}

/// How many entries a note names; the report «Що зміниться після перезакриття» has them all.
const NAMED: usize = 4;

/// «Дт 981 Кт 641 — 18 000,00, а було б 19 800,00 (+1 800,00)».
fn entry_text(e: &EntryChange) -> String {
    let sign = if e.delta > Amount::ZERO { "+" } else { "" };
    format!(
        "Дт {} Кт {} — {}, а було б {} ({sign}{})",
        e.dr,
        e.cr,
        amount(e.before),
        amount(e.after),
        amount(e.delta)
    )
}

/// The entries that change, step by step.
pub(super) fn entries_text(steps: &[StepImpact]) -> String {
    let all: usize = steps.iter().map(|s| s.changes.len()).sum();
    let mut left = NAMED;
    let mut parts = Vec::new();
    for s in steps {
        let named: Vec<String> = s.changes.iter().take(left).map(entry_text).collect();
        left -= named.len();
        if !named.is_empty() {
            parts.push(format!("«{}»: {}", s.label, named.join("; ")));
        }
    }
    let mut text = parts.join(". ");
    if all > NAMED {
        text.push_str(&format!(" і ще {}", all - NAMED));
    }
    text
}

/// The note of a month left as it is: what the update changed (`changed`), what closing the month
/// again would give, and that nothing has to be done. `kept`: the accountant decided to leave it
/// ([`super::trial::leave_as_is`]).
pub(crate) fn note(changed: &str, found: &Found, kept: bool) -> MonthNote {
    if kept {
        return MonthNote {
            short: "Закрито за попереднім розрахунком".into(),
            text: format!(
                "{changed}. {}Місяць лишено як є: його проводки й подана звітність ті самі. За потреби його можна перезакрити будь-коли",
                match found {
                    Found::Other { steps } if !steps.is_empty() =>
                        format!("{}. ", entries_text(steps)),
                    Found::Other { .. } | Found::Fails { .. } => String::new(),
                }
            ),
        };
    }
    match found {
        Found::Other { steps } if steps.is_empty() => MonthNote {
            short: "Закрито за попереднім розрахунком".into(),
            text: format!(
                "{changed}. Якби закрити місяць зараз, суми проводок були б ті самі, а записи регістрів чи аналітика — інші. Місяць лишається закритим: лишіть його як є або перезакрийте"
            ),
        },
        Found::Other { steps } => MonthNote {
            short: "Закрито за попереднім розрахунком".into(),
            text: format!(
                "{changed}. Якби закрити місяць зараз, проводки були б інші. {}. Місяць лишається закритим, його проводки й подана звітність ті самі. Лишіть його як є або перезакрийте: усі зміни показує «Що зміниться після перезакриття»",
                entries_text(steps)
            ),
        },
        Found::Fails { why } => MonthNote {
            short: "Закрито за попереднім розрахунком".into(),
            text: format!(
                "{changed}. Під час перевірки закрити місяць ще раз не вийшло: {}. Місяць лишається закритим, проводки й суми ті самі. Лишіть його як є або усуньте причину й перезакрийте",
                why.trim_end_matches('.')
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(dr: &str, cr: &str, before: &str, after: &str) -> EntryChange {
        let a = |s: &str| -> Amount { s.parse().expect("amount") };
        EntryChange {
            dr: dr.into(),
            dr_name: String::new(),
            cr: cr.into(),
            cr_name: String::new(),
            before: a(before),
            after: a(after),
            delta: a(after) - a(before),
        }
    }

    #[test]
    fn a_note_names_the_step_and_the_difference_and_counts_the_rest() {
        let step = |label: &str, changes: Vec<EntryChange>| StepImpact {
            code: label.into(),
            label: label.into(),
            changes,
        };
        let tax = change("981", "641", "18000", "19800");
        let one = note(
            "Крок змінено",
            &Found::Other {
                steps: vec![step("Податок на прибуток", vec![tax.clone()])],
            },
            false,
        );
        assert!(
            one.text.contains(
                "«Податок на прибуток»: Дт 981 Кт 641 — 18 000,00, а було б 19 800,00 (+1 800,00). "
            ),
            "{}",
            one.text
        );
        let less = change("93", "39", "500", "0");
        let many = entries_text(&[
            step("А", vec![tax.clone(), tax.clone(), less]),
            step("Б", vec![tax.clone(), tax.clone(), tax]),
        ]);
        assert!(many.contains("500,00, а було б 0,00"), "{many}");
        assert!(many.ends_with(" і ще 2"), "{many}");
    }
}
