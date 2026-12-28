//! What an update of the program does with the closed months: nothing that changes them.
//!
//! A release may correct a closing step or a past value of a built-in norm (the consumer price
//! index read by payroll indexation). Closing the months again could then give other entries, and
//! whether to do so is the accountant's decision. So the automatic step after an update
//! ([`Scope::Builtin`]: the server after an upgrade, `ledgerd bases reclose-after-update`) opens no
//! month. It runs the trial re-closing of each stale closed month, one month a call
//! ([`super::trial`]):
//!
//! * the same rows: the month is current again ([`Did::Kept`]);
//! * other rows, or a closing that does not pass: the month stays closed with the reason and the
//!   difference ([`Did::Left`], [`super::left`]), and holds up neither the closing of the next
//!   months nor the statements;
//! * a month the accountant changed: it is the accountant's, and the step ends there.
//!
//! **A chain** opens the closed months and closes them again. It is begun only by the seeding of a
//! demo database ([`Scope::Any`], «Дозаповнити демо-дані»), which closes every stale month again
//! whoever changed it. A chain that an earlier release began by itself is in the database and goes
//! on to its end whatever the scope, because it has already opened the months:
//!
//! 1. **The reopening**, one month per call, from the last month of the chain back to its first
//!    (`closing.month.reopen` with [`REASON`], recorded in the closing journal and the journal of
//!    changes; a month of a year with filed statements gets the reason it needs). A call unposts
//!    one closing document, not the 19 of a full database at once. The chain is written into the
//!    database (`sys_core_base_meta`, [`key`]): the months and whether each was closed with the
//!    lock date.
//! 2. **The closings**, one month per call, in order (`closing.month.close` with the lock the month
//!    had). A month the accountant closed meanwhile counts as done; a month of the chain reopened
//!    meanwhile stops the chain (the accountant is working on it); a closing that fails ends the
//!    chain with its reason, and the months after it stay open, as after a failed closing from the
//!    screen: they say that the program opened them ([`opened_again`]). A chain of an earlier
//!    release may be partial: it stops before the month it leaves, the months from it on stay open,
//!    and the chain stays in the database as left ([`left`]). `closing.month.list` names the reason
//!    on those months, a month the accountant closes counts as done, and [`Scope::Any`] closes the
//!    rest.
//!
//! Nothing is recalculated: the documents keep their postings, and a closing gives the entries it
//! gave unless a closing step itself changed or reads the changed norm.

use std::collections::BTreeSet;

use kernel::{Id, Period};
use serde::{Deserialize, Serialize};

use super::absent::Operation;
use super::fingerprint::{RecloseCause, RecloseCauses, Staleness};
use super::left::UserNorms;
use super::orchestrator::{ClosingState, PeriodRow, ReopenReport};
use super::trial::{Outcome, Which};
use super::usecases::MonthClosed;
use crate::codes::CodeEnum;
use crate::ctx::{ReadCtx, WriteCtx};
use crate::error::{Error, Result};
use crate::platform::ledger::norms::Origin;

/// The reason of the reopening the chain records (`closing.month.reopen {reason}`).
pub const REASON: &str = "Оновлення програми змінило значення вбудованих норм, які брали розрахунки закритих місяців: програма перезакриває ці місяці";

/// The reopening reason for a chain begun because the closing steps have other versions than those
/// the months were closed by; the step labels follow.
pub const REASON_STEPS: &str = "Оновлення програми змінило розрахунок кроків закриття, і результат закритих місяців інший. Програма перезакриває ці місяці. Кроки";

/// The prefix of the `sys_core_base_meta` key that stores an organization's chain ([`key`]).
pub const KEY_PREFIX: &str = "closing.after_update.";

/// The `sys_core_base_meta` key of the chain of `org`.
pub fn key(org: &Id) -> String {
    format!("{KEY_PREFIX}{org}")
}

/// What a [`step`] may do with the stale months.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Only try them: no month is opened (the server, the console).
    Builtin,
    /// Open and close again every closed month from the first stale one (the demo seeding).
    Any,
}

/// A month of a chain: the period and whether it was closed with the lock date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainMonth {
    pub period: Period,
    pub lock: bool,
}

/// The month a partial chain leaves to the accountant, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftMonth {
    pub period: Period,
    pub reason: String,
}

/// An organization's chain, stored in the database while it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Chain {
    months: Vec<ChainMonth>,
    /// How many months of the chain are reopened, from its last one back.
    #[serde(default)]
    reopened: usize,
    /// How many months of the chain are closed again.
    done: usize,
    /// For a partial chain of an earlier release, how many of its months the program closes again
    /// (the rest, from [`Chain::left`] on, is the accountant's); `None` means all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    until: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    left: Option<LeftMonth>,
    /// A changed built-in norm began the chain ([`REASON`]).
    #[serde(default = "yes", skip_serializing_if = "Clone::clone")]
    norms: bool,
    /// The labels of the changed steps that began the chain ([`REASON_STEPS`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    steps: Vec<String>,
}

fn yes() -> bool {
    true
}

impl Chain {
    /// The reopening reason of its months: what began it.
    fn reason(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.norms || self.steps.is_empty() {
            parts.push(REASON.to_string());
        }
        if !self.steps.is_empty() {
            let labels: Vec<String> = self.steps.iter().map(|l| format!("«{l}»")).collect();
            parts.push(format!("{REASON_STEPS}: {}", labels.join(", ")));
        }
        parts.join(". ")
    }

    /// How many months of the chain `scope` closes again.
    fn until(&self, scope: Scope) -> usize {
        match (scope, self.until) {
            (Scope::Builtin, Some(n)) => n.min(self.months.len()),
            _ => self.months.len(),
        }
    }
}

/// The norms that have a version of the accountant (any, withdrawn too): the code and the earliest
/// «діє з» of its versions.
pub(super) fn user_norms(ctx: &ReadCtx<'_>) -> Result<UserNorms> {
    let mut out = UserNorms::new();
    for v in ctx.norm_layer(Origin::User)? {
        out.entry(v.code)
            .and_modify(|d| *d = (*d).min(v.valid_from))
            .or_insert(v.valid_from);
    }
    Ok(out)
}

/// The changed norm of month `period` whose change may be the accountant's: the norm has an
/// accountant's version from the month's last day or earlier (a version from a later month does not
/// affect this month: the months before it are the program's).
pub(super) fn user_change<'a>(
    stale: &'a Staleness,
    user: &UserNorms,
    period: Period,
) -> Option<&'a crate::platform::ledger::norm_usage::NormChange> {
    stale.norms.iter().find(|c| {
        user.get(&c.code)
            .is_some_and(|from| *from <= period.last_day())
    })
}

/// The closed months of `org` with their lock flag, in order.
fn closed_with_lock(ctx: &ReadCtx<'_>, org: &Id) -> Result<Vec<ChainMonth>> {
    let mut stmt = ctx.conn().prepare_cached(
        "SELECT period, locked FROM pri_core_closing_periods
          WHERE org_id = ?1 AND state = ?2 ORDER BY period",
    )?;
    let rows = stmt.query_map(rusqlite::params![org, ClosingState::Closed.sql()], |r| {
        Ok(ChainMonth {
            period: r.get(0)?,
            lock: r.get(1)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The first of `months` with rows of a module the build lacks, and why it is not closed again.
fn absent_author(
    ctx: &ReadCtx<'_>,
    org: &Id,
    months: &[ChainMonth],
) -> Result<Option<(Period, String)>> {
    for m in months {
        if let Some(why) = super::absent::refusal(ctx, org, m.period, Operation::Close)? {
            return Ok(Some((m.period, why)));
        }
    }
    Ok(None)
}

/// Some closed month of `org` was closed by other norms or closing steps than the program has now:
/// a [`step`] has what to look at.
pub fn pending(ctx: &ReadCtx<'_>, org: &Id) -> Result<bool> {
    super::fingerprint::changed_by_the_program(ctx, org)
}

/// The chain of `org` stored in the database, if one is running.
fn load(ctx: &ReadCtx<'_>, org: &Id) -> Result<Option<Chain>> {
    use rusqlite::OptionalExtension;
    let text: Option<String> = ctx
        .conn()
        .prepare_cached("SELECT value FROM sys_core_base_meta WHERE key = ?1")?
        .query_row([key(org)], |r| r.get(0))
        .optional()?;
    Ok(match text {
        Some(t) => Some(serde_json::from_str(&t)?),
        None => None,
    })
}

fn save(ctx: &WriteCtx<'_>, org: &Id, chain: &Chain) -> Result<()> {
    let text = serde_json::to_string(chain)?;
    crate::platform::base_meta::put(ctx.conn(), &key(org), &text)
}

fn remove(ctx: &WriteCtx<'_>, org: &Id) -> Result<()> {
    crate::platform::base_meta::remove(ctx.conn(), &key(org))
}

/// The params of `closing.month.close` of a month of the chain.
#[derive(Serialize)]
struct CloseParams {
    org: Id,
    period: Period,
    lock: bool,
}

/// The params of `closing.month.reopen` of a month of the chain.
#[derive(Serialize)]
struct ReopenParams {
    org: Id,
    period: Period,
    reason: String,
}

/// A chain of `org` runs ([`step`] continues it), or a partial one left its last months.
pub fn running(ctx: &ReadCtx<'_>, org: &Id) -> Result<bool> {
    Ok(load(ctx, org)?.is_some())
}

/// The month that a partial chain of `org` left to the accountant, and why, once the program has
/// closed the months before it: the months from it on stay open until the
/// accountant (or the demo seeding) closes them.
pub fn left(ctx: &ReadCtx<'_>, org: &Id) -> Result<Option<LeftMonth>> {
    Ok(load(ctx, org)?.and_then(|c| {
        let until = c.until(Scope::Builtin);
        (c.reopened >= c.months.len() && c.done >= until)
            .then_some(c.left)
            .flatten()
    }))
}

/// Whether any organization of the database has a chain that is running or has left its last months
/// (seeding a demo database is not complete while one does).
pub fn any_running(ctx: &ReadCtx<'_>) -> Result<bool> {
    let n: i64 = ctx.conn().query_row(
        "SELECT count(*) FROM sys_core_base_meta WHERE key LIKE ?1",
        [format!("{KEY_PREFIX}%")],
        |r| r.get(0),
    )?;
    Ok(n > 0)
}

/// The months that a chain opened and that are not closed again, with what their note says.
pub(super) struct OpenedAgain {
    /// The months in order.
    months: Vec<Period>,
    /// The chain is still in the database: the server goes on with it.
    running: bool,
}

/// How the reasons began by which an earlier release reopened the months of a corrected step.
const FORMER_REASON: &str = "Оновлення програми виправило крок ";

/// Whether the program, not the accountant, reopened a month for this reason of the journal.
fn own_reason(reason: &str) -> bool {
    [REASON, REASON_STEPS, FORMER_REASON]
        .iter()
        .any(|own| reason.starts_with(own))
}

/// The open months of `org` that were last reopened by a chain, not by the accountant: the reason
/// of the reopening in the journal of changes says so (also in a database where an earlier release
/// left them open). `rows` are the closing records of the organization.
pub(super) fn opened_again(ctx: &ReadCtx<'_>, org: &Id, rows: &[PeriodRow]) -> Result<OpenedAgain> {
    use rusqlite::OptionalExtension;
    let mut months = Vec::new();
    for row in rows.iter().filter(|r| r.state != ClosingState::Closed) {
        let details: Option<String> = ctx
            .conn()
            .prepare_cached(
                "SELECT details FROM pri_core_audit_entries
                  WHERE entity = ?1 AND entity_id = ?2 AND action = 'REOPEN_MONTH'
                  ORDER BY id DESC LIMIT 1",
            )?
            .query_row(
                rusqlite::params![
                    crate::audit::AuditEntity::Period.code(),
                    format!("{org}:{}", row.period)
                ],
                |r| r.get(0),
            )
            .optional()?;
        let details: Option<serde_json::Value> = details
            .map(|d| serde_json::from_str(&d))
            .transpose()
            .map_err(|e| {
                crate::error::Error::internal(format!(
                    "деталі запису журналу змін про місяць {} не є JSON: {e}",
                    row.period
                ))
            })?;
        let reason = details.as_ref().and_then(|d| d["reason"].as_str());
        if reason.is_some_and(own_reason) {
            months.push(row.period);
        }
    }
    Ok(OpenedAgain {
        running: !months.is_empty() && running(ctx, org)?,
        months,
    })
}

impl OpenedAgain {
    /// The note of the open month `period`; `None` if no chain opened it.
    pub(super) fn note(&self, period: Period) -> Option<String> {
        let first = self
            .months
            .first()
            .filter(|_| self.months.contains(&period))?;
        Some(if self.running {
            "Місяць відкрила програма після оновлення, щоб закрити його ще раз, і ще не закрила. Якщо за кілька хвилин він не закриється, перезапустіть програму: вона продовжить".to_string()
        } else {
            format!(
                "Місяць відкрила програма після оновлення, щоб закрити його ще раз, і не змогла закрити {}: причина — у кроках закриття того місяця. Виправте її й закрийте відкриті місяці по черзі, починаючи з нього",
                first.label_ua()
            )
        })
    }
}

/// What one [`step`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Did {
    /// Nothing to do: no chain is running and no norm has changed any closed month.
    Nothing,
    /// A month of the chain reopened (the chain reopens its months from the last one back, a
    /// month a step: the reopening of a month unposts its closing document).
    Reopened(Period),
    /// A month of the chain closed again (or found closed by the accountant).
    Closed(Period),
    /// A stale closed month whose trial re-closing produced the same closing, row for row: it is
    /// current again and is not reopened ([`super::trial`]). The next stale month may follow.
    Kept(Period),
    /// A closed month is left as it is ([`super::left`]), or a partial chain left its last months:
    /// the month and why.
    Left {
        period: Period,
        reason: String,
        /// The next stale month may follow.
        next: bool,
    },
    /// A month of the chain failed to close: the chain has ended, and the months after it stay
    /// open.
    Failed { period: Period, reason: String },
    /// A month the chain had closed again was reopened meanwhile: the chain stopped there.
    Stopped { period: Period, reason: String },
}

/// The outcome of one [`step`] of `org`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub did: Did,
    /// The number of months of the chain that the program closes again (0: no chain; for a partial
    /// chain, the months before the one it leaves).
    pub months: usize,
    /// The number of months of the chain closed again so far.
    pub done: usize,
    /// A partial chain has closed its last month: the next step reports which months it leaves.
    pub left_next: bool,
}

impl Step {
    /// The chain goes on: call [`step`] again.
    pub fn more(&self) -> bool {
        match self.did {
            Did::Reopened(_) | Did::Kept(_) => true,
            Did::Closed(_) => self.done < self.months || self.left_next,
            Did::Left { next, .. } => next,
            Did::Nothing | Did::Failed { .. } | Did::Stopped { .. } => false,
        }
    }

    fn of(did: Did, months: usize, done: usize) -> Step {
        Step {
            did,
            months,
            done,
            left_next: false,
        }
    }
}

/// One step of `org`: the next month of its chain, or, without a chain, the next stale month.
pub fn step(ctx: &mut WriteCtx<'_>, org: &Id, scope: Scope) -> Result<Step> {
    super::orchestrator::ensure_org(ctx, org)?;
    let Some(mut chain) = load(ctx, org)? else {
        return next_stale(ctx, org, scope);
    };
    // A chain that a build with every module began waits for such a build.
    if let Some((period, reason)) = absent_author(&ctx.read(), org, &chain.months)? {
        return Ok(Step::of(left_whole(period, reason), 0, 0));
    }
    let closed: BTreeSet<Period> = super::recorded_closed_months(&ctx.read(), org)?
        .into_iter()
        .collect();
    let months = chain.months.len();
    if chain.reopened < months {
        return reopen_next(ctx, org, chain, &closed);
    }
    let until = chain.until(scope);
    // The chain closed this month again and someone reopened it: the accountant is working on it
    // now.
    if let Some(m) = chain.months[..chain.done.min(months)]
        .iter()
        .find(|m| !closed.contains(&m.period))
    {
        remove(ctx, org)?;
        return Ok(Step::of(
            Did::Stopped {
                period: m.period,
                reason: format!(
                    "{} відкрито, поки програма перезакривала місяці після оновлення: перезакриття зупинено, решту місяців закрийте в «Закритті періоду»",
                    m.period.label_ua()
                ),
            },
            until,
            chain.done,
        ));
    }
    if chain.done >= until {
        return left_step(ctx, org, chain, &closed);
    }
    let Some(next) = chain.months.get(chain.done).copied() else {
        remove(ctx, org)?;
        return Ok(Step::of(Did::Nothing, until, chain.done));
    };
    if !closed.contains(&next.period) {
        let report: MonthClosed = serde_json::from_value(ctx.call_method(
            "closing.month.close",
            serde_json::to_value(CloseParams {
                org: *org,
                period: next.period,
                lock: next.lock,
            })?,
        )?)?;
        if !report.closed {
            remove(ctx, org)?;
            return Ok(Step::of(
                Did::Failed {
                    period: next.period,
                    reason: report
                        .error
                        .unwrap_or_else(|| format!("{} не закрито", next.period.label_ua())),
                },
                until,
                chain.done,
            ));
        }
    }
    chain.done += 1;
    let left_next = chain.done >= until && until < months;
    if chain.done >= until && !left_next {
        remove(ctx, org)?;
    } else {
        save(ctx, org, &chain)?;
    }
    Ok(Step {
        did: Did::Closed(next.period),
        months: until,
        done: chain.done,
        left_next,
    })
}

/// A partial chain whose months before the left one have been closed again: the
/// months from the left one on are the accountant's. Those the accountant has closed since count as
/// done. Once every month is closed, the chain is over; otherwise the step reports again why they
/// are left. The chain stays in the database, so the server also reports it after its next start.
fn left_step(
    ctx: &mut WriteCtx<'_>,
    org: &Id,
    mut chain: Chain,
    closed: &BTreeSet<Period>,
) -> Result<Step> {
    let until = chain.until(Scope::Builtin);
    let months = chain.months.len();
    while chain
        .months
        .get(chain.done)
        .is_some_and(|m| closed.contains(&m.period))
    {
        chain.done += 1;
    }
    let left = match chain.left.clone() {
        Some(l) if chain.done < months => l,
        // Every month is closed (or the chain has no left month): nothing remains.
        _ => {
            remove(ctx, org)?;
            return Ok(Step::of(Did::Nothing, until, until));
        }
    };
    save(ctx, org, &chain)?;
    Ok(Step::of(left_whole(left.period, left.reason), until, until))
}

/// The months stay as they are, and no other month follows.
fn left_whole(period: Period, reason: String) -> Did {
    Did::Left {
        period,
        reason,
        next: false,
    }
}

/// Tries the next stale closed month ([`super::trial`]). An automatic step leaves a month whose
/// closing would differ as it is and says why; the seeding of a demo database begins a chain from
/// it.
fn next_stale(ctx: &mut WriteCtx<'_>, org: &Id, scope: Scope) -> Result<Step> {
    let which = match scope {
        Scope::Builtin => Which::Untried,
        Scope::Any => Which::First,
    };
    // A waiting writer stops the trial: 1009 `GAVE_WAY` ends this call with nothing kept, and the
    // call is repeated when the database is free (`platform::trial`).
    let (period, causes, program) = match super::trial::step_of(ctx, org, which)? {
        Outcome::Nothing => return Ok(Step::of(Did::Nothing, 0, 0)),
        Outcome::Kept(p) => return Ok(Step::of(Did::Kept(p), 0, 0)),
        Outcome::Differs {
            period,
            causes,
            program,
        } => (period, causes, program),
    };
    if scope == Scope::Any {
        return begin(ctx, org, period, &causes);
    }
    // The accountant's data changed it: the month is the accountant's, and says so itself.
    if !program {
        return Ok(Step::of(Did::Nothing, 0, 0));
    }
    let reason = super::orchestrator::left_reason(&ctx.read(), org, period)?;
    Ok(Step::of(
        Did::Left {
            period,
            reason,
            next: true,
        },
        0,
        0,
    ))
}

/// Begins the chain of the closed months from `first`: reopens its last month.
fn begin(ctx: &mut WriteCtx<'_>, org: &Id, first: Period, causes: &RecloseCauses) -> Result<Step> {
    let months: Vec<ChainMonth> = closed_with_lock(&ctx.read(), org)?
        .into_iter()
        .filter(|m| m.period >= first)
        .collect();
    // The chain reopens all its months: none may have rows of a module the build lacks.
    if let Some((period, reason)) = absent_author(&ctx.read(), org, &months)? {
        return Ok(Step::of(left_whole(period, reason), 0, 0));
    }
    let mut norms = false;
    let mut steps = Vec::new();
    for c in causes.all() {
        match c {
            RecloseCause::StepVersion { label, .. } => steps.push(label.clone()),
            RecloseCause::NormChanged { .. } => norms = true,
            RecloseCause::InputChanged { .. } | RecloseCause::AnalyticsOnly => {}
        }
    }
    let closed: BTreeSet<Period> = super::recorded_closed_months(&ctx.read(), org)?
        .into_iter()
        .collect();
    let chain = Chain {
        months,
        reopened: 0,
        done: 0,
        until: None,
        left: None,
        norms,
        steps,
    };
    reopen_next(ctx, org, chain, &closed)
}

/// Reopens the next month of the chain, going back from its last one (`closing.month.reopen` with
/// the reason of the chain): each step unposts one closing document, not the whole chain in one
/// transaction (reopening 19 months of a full database held its write connection for 30–80 s). A
/// month found already open (the accountant reopened it) counts as reopened.
fn reopen_next(
    ctx: &mut WriteCtx<'_>,
    org: &Id,
    mut chain: Chain,
    closed: &BTreeSet<Period>,
) -> Result<Step> {
    let months = chain.months.len();
    let Some(index) = months.checked_sub(chain.reopened.saturating_add(1)) else {
        return Err(Error::internal(
            "перезакриття після оновлення: усі місяці ланцюжка вже відкрито",
        ));
    };
    let Some(m) = chain.months.get(index).copied() else {
        return Err(Error::internal(
            "перезакриття після оновлення: місяця ланцюжка немає",
        ));
    };
    if closed.contains(&m.period) {
        let report: ReopenReport = serde_json::from_value(ctx.call_method(
            "closing.month.reopen",
            serde_json::to_value(ReopenParams {
                org: *org,
                period: m.period,
                reason: chain.reason(),
            })?,
        )?)?;
        if !report.reopened.contains(&m.period) {
            return Err(Error::internal(format!(
                "перезакриття після оновлення: {} не відкрито",
                m.period
            )));
        }
    }
    chain.reopened += 1;
    save(ctx, org, &chain)?;
    Ok(Step::of(Did::Reopened(m.period), months, 0))
}

/// The organizations of the database that have a closed month or a running chain, in order: those
/// whose months [`step`] may close again.
pub fn organizations(ctx: &ReadCtx<'_>) -> Result<Vec<Id>> {
    let mut stmt = ctx.conn().prepare_cached(
        "SELECT org_id FROM pri_core_closing_periods WHERE state = ?3
         UNION SELECT substr(key, ?1) FROM sys_core_base_meta WHERE key LIKE ?2
         ORDER BY 1",
    )?;
    let start = i64::try_from(KEY_PREFIX.chars().count())
        .map_err(Error::internal)?
        .saturating_add(1);
    let pattern = format!("{KEY_PREFIX}%");
    let rows = stmt.query_map(
        rusqlite::params![start, pattern, ClosingState::Closed.sql()],
        |r| r.get::<_, Id>(0),
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A month an earlier release reopened to correct a step and left open still says so.
    #[test]
    fn the_reasons_of_the_program_are_told_from_those_of_the_accountant() {
        for own in [
            REASON,
            REASON_STEPS,
            "Оновлення програми виправило крок «Списання рахунків класу 8»: він повторно списував суми",
            "Оновлення програми виправило крок «Закриття доходів і витрат»: вирахування з доходу",
        ] {
            assert!(own_reason(own), "{own}");
        }
        assert!(!own_reason("Виправляємо накладну постачальника"));
    }
}
