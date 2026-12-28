//! The trial re-closing of a closed month that «потребує перезакриття»: does closing it again
//! change anything?
//!
//! A closed month is stale when an input it read has changed, a norm it read has changed its value,
//! or a release has changed the version of a closing step it was closed by ([`super::Staleness`]).
//! Most such changes change nothing in the closing: a document that does not touch the accounts the
//! steps read, or a step correction that concerns other cases. Without the trial, each of them
//! would leave the month to the accountant, and every correction of a step would need its own
//! detector for the existing databases (such as `after_update::months_with_class8_regross`).
//!
//! The trial is one write call ([`step`]) in **one transaction of the real database**, with the dry
//! run inside it rolled back whole («без копії бази, з поступкою»; «на копії бази не рахуємо»,
//! because a database grows to gigabytes):
//!
//! 1. the **first** stale closed month of an organization that has not been tried in its present
//!    state is closed
//!    again in a probe of the call's transaction ([`WriteCtx::probe`]), and its rows are compared
//!    row for row with those of its closing document (the digest of the document's books by source,
//!    [`crate::platform::ledger::digest`]); the probe is rolled back. Nothing from the run is
//!    committed, whatever happens inside it: a commit on the connection during a probe is turned
//!    into a rollback (`store::profile::forbid_commits`);
//! 2. **the trial gives way to a writer**: the run goes on the trial executor
//!    ([`crate::platform::trial`]), which checks whether a writer is waiting for the database (the
//!    server's queue of the write permit, or a `BEGIN IMMEDIATE` from another connection) every few
//!    thousand SQLite instructions and at every boundary of a closing step. Then the run stops and
//!    the call ends with 1009 `GAVE_WAY`, having written nothing: try again when the database is
//!    free. A writer waits for one such check at most (`platform::writers::most_looks_waited`);
//! 3. the verdict, in the same transaction after the rollback of the run: if the rows are the same,
//!    the month keeps what it reads now ([`super::orchestrator::rekey_closed_month`]: a new mark,
//!    no longer «потребує перезакриття»; the figures it was closed with stay), and the change journal records «зміни не впливають на
//!    закриття» (`TRIAL_KEPT`, also where the causes of a later change are read from). If the rows
//!    differ (or the closing fails), the month stays closed, and the attempt is kept with the state
//!    of the inputs at which it was made ([`state_of`]), the named causes ([`super::causes`]) and
//!    what was found ([`Found`]). [`Outcome::Differs`] says who changed the month: only the program
//!    (its steps, its norms), and then the month is left as it is ([`super::left`]) and the later
//!    ones are tried each on the books as they are; or the accountant, and then it is to be closed
//!    again, and the months after it wait. A month tried is not tried again in the same state.
//!
//! The trial is started when the database is free (the background loop of the server); a writer
//! that arrives meanwhile waits for one check of the trial, not for the month.

use std::collections::BTreeSet;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use kernel::{Id, Period};

use super::fingerprint::{RecloseCauses, Staleness, inputs_fingerprints};
use super::left::{Found, UserNorms, by_the_program};
use super::orchestrator::{
    ClosingState, Judged, PeriodRow, closed_stalenesses, closed_with_lock, ensure_org,
    failure_cause, load_rows, rekey_closed_month, run_month, staleness_of, stalenesses_of,
};
use crate::accounting::format::period_title;
use crate::audit::AuditEntity;
use crate::ctx::{ReadCtx, WriteCtx};
use crate::error::{Error, Result};
use crate::platform::ledger::digest::recorder_digests;
use crate::platform::writers::Rank;
use crate::typed::Ref;

/// What a trial of a month found, kept in `pri_core_closing_periods.trial`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tried {
    /// The state of the inputs at which it was tried ([`state_of`]).
    state: String,
    causes: RecloseCauses,
    /// Only the program changed the month ([`by_the_program`]).
    #[serde(default)]
    program: bool,
    /// What closing the month again gives. `None` in a record of a release that did not keep it:
    /// such a month is tried again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    found: Option<Found>,
    /// The accountant leaves the month as it is ([`leave_as_is`]): nothing reminds of it until a
    /// trial finds something else.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    kept: bool,
}

impl Tried {
    /// The record of `row`, if it says what was found.
    fn of(row: &PeriodRow) -> Result<Option<Tried>> {
        let Some(text) = &row.trial else {
            return Ok(None);
        };
        Ok(Some(serde_json::from_str::<Tried>(text)?).filter(|t| t.found.is_some()))
    }
}

/// What one [`step`] did.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// No closed month is stale (or a chain is closing them again): there is nothing to try.
    Nothing,
    /// The month closing came out the same: the month is current again.
    Kept(Period),
    /// The month closing differs (or fails): the month stays closed as it was. A month already
    /// tried at its current state returns the kept answer without a dry run.
    Differs {
        period: Period,
        causes: RecloseCauses,
        /// Only the program changed it: it is left as it is ([`super::left`]).
        program: bool,
    },
}

/// The causes kept by the last trial of a closed month (`pri_core_closing_periods.trial`) and
/// whether only the program changed it; `None` if no trial is kept. `closing.trial.step` reads this
/// for its response after the commit.
pub(crate) fn kept_trial(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
) -> Result<Option<(RecloseCauses, bool)>> {
    let row = load_rows(ctx, org)?
        .into_iter()
        .find(|r| r.period == period);
    match row.and_then(|r| r.trial) {
        Some(text) => {
            let tried = serde_json::from_str::<Tried>(&text)?;
            Ok(Some((tried.causes, tried.program)))
        }
        None => Ok(None),
    }
}

/// The state at which a month is tried: its inputs, the step versions and the norms it read, as
/// they are now. A change to any of them calls for a new trial.
fn state_of(ctx: &ReadCtx<'_>, org: &Id, row: &PeriodRow, stale: &Staleness) -> Result<String> {
    let inputs = inputs_fingerprints(ctx, org, &[row.period])?
        .pop()
        .ok_or_else(|| Error::internal("a closed month without the fingerprint of its inputs"))?;
    Ok(format!(
        "{}|{}{}",
        inputs.regulated,
        inputs.full,
        program_state(ctx, stale)?
    ))
}

/// The end of [`state_of`]: what an update of the program changes, the step versions and the norms.
fn program_state(ctx: &ReadCtx<'_>, stale: &Staleness) -> Result<String> {
    let versions = serde_json::to_string(&super::fingerprint::step_versions(ctx.app()))?;
    let norms = serde_json::to_string(
        &stale
            .norms
            .iter()
            .map(|n| (&n.code, n.from, &n.after))
            .collect::<Vec<_>>(),
    )?;
    Ok(format!("|{versions}|{norms}"))
}

/// What the trial of the closed month `row` found, if it answers for the program as it is now: the
/// steps and the norms are those the month was tried by. The caller asks about a month whose inputs
/// have not changed since its closing, so they are not read.
pub(super) fn found(
    ctx: &ReadCtx<'_>,
    row: &PeriodRow,
    stale: &Staleness,
) -> Result<Option<Found>> {
    match Tried::of(row)? {
        Some(tried) if tried.state.ends_with(&program_state(ctx, stale)?) => Ok(tried.found),
        _ => Ok(None),
    }
}

/// Whether the accountant leaves the month `row` as it is, for a month that [`found`] answers for.
pub(super) fn kept_as_is(row: &PeriodRow) -> Result<bool> {
    Ok(Tried::of(row)?.is_some_and(|t| t.kept))
}

/// The accountant leaves the closed month `period` as it is after an update of the program: the
/// decision joins the record of the trial and the journal of changes. No entry and no lock date
/// changes. 1006 if the month is not left as it was closed ([`super::left`]); a month left already
/// is not written again.
pub(super) fn leave_as_is(ctx: &mut WriteCtx<'_>, org: &Id, period: Period) -> Result<()> {
    ensure_org(&ctx.read(), org)?;
    let row = load_rows(ctx, org)?
        .into_iter()
        .find(|r| r.period == period && r.state == ClosingState::Closed);
    let mut tried = match &row {
        Some(row) => {
            let stale = staleness_of(ctx, org, row)?;
            let user = super::after_update::user_norms(ctx)?;
            match super::left::left(ctx, row, &stale, &user)? {
                Some(_) => Tried::of(row)?,
                None => None,
            }
        }
        None => None,
    }
    .ok_or_else(|| {
        Error::business(format!(
            "{} не закрито за попереднім розрахунком: лишати як є нічого",
            period_title(period)
        ))
    })?;
    if tried.kept {
        return Ok(());
    }
    tried.kept = true;
    keep(ctx, org, period, &tried)?;
    let doc = row.and_then(|r| r.doc_id).map(Ref::new);
    super::usecases::period_entry(ctx, "KEEP_MONTH", org, period, doc, &[])?;
    ctx.notify(AuditEntity::Closing, org, ClosingState::Closed.code());
    Ok(())
}

/// The closed months of `rows` that the program has yet to try after its update, in order: those it
/// alone changed, up to the first month of the accountant (the months after it wait). Empty if no
/// trial will run (a chain or a closing plan holds the months). `judged`: the months compared with
/// the ledger already; only the others are read.
pub(super) fn awaited(
    ctx: &ReadCtx<'_>,
    org: &Id,
    rows: &[PeriodRow],
    judged: &Judged,
) -> Result<BTreeSet<Period>> {
    let mut out = BTreeSet::new();
    if super::plan::runs(ctx, org)? || super::after_update::running(ctx, org)? {
        return Ok(out);
    }
    let user = super::after_update::user_norms(ctx)?;
    let closed: Vec<&PeriodRow> = rows
        .iter()
        .filter(|r| r.state == ClosingState::Closed)
        .collect();
    let others: Vec<Period> = closed
        .iter()
        .map(|r| r.period)
        .filter(|p| !judged.contains_key(p))
        .collect();
    let read = if others.is_empty() {
        Judged::new()
    } else {
        closed_stalenesses(ctx, org, rows, &others)?
    };

    for row in closed {
        let stale = judged
            .get(&row.period)
            .or_else(|| read.get(&row.period))
            .ok_or_else(|| Error::internal("a closed month without its staleness"))?;
        if stale.regulated_current() {
            continue;
        }
        if !by_the_program(stale, &user, row.period)
            || ctx.absent_author_of_month(org, row.period)?.is_some()
        {
            break;
        }
        if found(ctx, row, stale)?.is_none() {
            out.insert(row.period);
        }
    }
    Ok(out)
}

/// Which stale closed month is tried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Which {
    /// The first one, also if it was left as it is before (the seeding of a demo database closes
    /// such months again).
    First,
    /// The first one that the program has not tried yet; a month left as it is is passed over.
    Untried,
}

/// The stale closed month to try with what judges it.
struct Candidate {
    row: PeriodRow,
    stale: Staleness,
    /// The current [`state_of`].
    state: String,
    program: bool,
    /// The kept attempt of the same state, if any.
    tried: Option<Tried>,
}

/// The month to try next, unless a chain closes the months again.
fn candidate(ctx: &ReadCtx<'_>, org: &Id, which: Which) -> Result<Option<Candidate>> {
    ensure_org(ctx, org)?;
    // A chain closes the months again: they are not to be judged meanwhile.
    if super::after_update::running(ctx, org)? {
        return Ok(None);
    }
    let rows: Vec<PeriodRow> = load_rows(ctx, org)?
        .into_iter()
        .filter(|r| r.state == ClosingState::Closed)
        .collect();
    let stale = stalenesses_of(ctx, org, &rows.iter().collect::<Vec<_>>())?;
    let mut user: Option<UserNorms> = None;
    for (row, stale) in rows.into_iter().zip(stale) {
        if stale.is_current() {
            continue;
        }
        // A month with rows of a module the build lacks cannot be closed here, not even in a trial.
        if ctx.absent_author_of_month(org, row.period)?.is_some() {
            return Ok(None);
        }
        let user = match &user {
            Some(read) => read,
            None => user.insert(super::after_update::user_norms(ctx)?),
        };
        let program = by_the_program(&stale, user, row.period);
        if which == Which::Untried && program && found(ctx, &row, &stale)?.is_some() {
            continue;
        }
        let state = state_of(ctx, org, &row, &stale)?;
        let tried = Tried::of(&row)?.filter(|t| t.state == state);
        // A change of the analytics alone holds nothing up either.
        if which == Which::Untried && stale.regulated_current() && tried.is_some() {
            continue;
        }
        return Ok(Some(Candidate {
            row,
            stale,
            state,
            program,
            tried,
        }));
    }
    Ok(None)
}

/// Writes the attempt of the closed month `period`.
fn keep(ctx: &mut WriteCtx<'_>, org: &Id, period: Period, tried: &Tried) -> Result<()> {
    let tried = serde_json::to_string(tried)?;
    crate::platform::write_guard::platform_write(|| {
        ctx.conn().execute(
            "UPDATE pri_core_closing_periods SET trial = ?3 WHERE org_id = ?1 AND period = ?2",
            rusqlite::params![org, period, tried],
        )
    })?;
    // The closing record changed (its trial, read as `ClosingRecord`).
    super::orchestrator::note_closing_record(ctx, org, period);
    Ok(())
}

/// The causes of the candidate month, at least one.
fn named(ctx: &ReadCtx<'_>, org: &Id, c: &Candidate) -> Result<RecloseCauses> {
    let period = c.row.period;
    RecloseCauses::of(super::causes::causes(
        ctx,
        org,
        period,
        &c.row.ran_at,
        &c.stale,
        c.row.sections.as_deref(),
    )?)
    .ok_or_else(|| {
        Error::internal(format!(
            "пробне перезакриття: {period} не актуальний, а причини не названо"
        ))
    })
}

/// Tries the first stale closed month of `org` that the program has not tried yet (see the module
/// doc): probes its closing in the call's transaction on the trial executor, rolls it back and then
/// gives the verdict. 1009 `GAVE_WAY` means a writer was waiting, and nothing is written.
pub fn step(ctx: &mut WriteCtx<'_>, org: &Id) -> Result<Outcome> {
    step_of(ctx, org, Which::Untried)
}

/// [`step`] of the month that `which` names.
pub(super) fn step_of(ctx: &mut WriteCtx<'_>, org: &Id, which: Which) -> Result<Outcome> {
    let Some(c) = candidate(&ctx.read(), org, which)? else {
        return Ok(Outcome::Nothing);
    };
    let period = c.row.period;
    if let Some(tried) = c.tried {
        // Already tried at its current state: returns the same answer without running the closing
        // again.
        return Ok(Outcome::Differs {
            period,
            causes: tried.causes,
            program: tried.program,
        });
    }

    let doc = c
        .row
        .doc_id
        .ok_or_else(|| Error::internal(format!("закритий {period} без документа закриття")))?;
    let lock = closed_with_lock(ctx, org, period)?;
    let before = recorder_digests(ctx.conn(), &doc)?;
    let kept_entries = super::impact::entries_of(&ctx.read(), &doc)?;

    // The run gives way to a waiting writer: 1009 `GAVE_WAY` ends the call and nothing is kept.
    let conn = ctx.conn();
    // A check of a closed month is a computation (a background one in the server loop).
    let after = crate::platform::trial::run(conn, Rank::Computation, || {
        ctx.probe(|c| {
            let run = run_month(c, org, period, lock)?;
            if run.failed {
                return Ok(Err(failure_cause(&run.steps)));
            }
            let digests = recorder_digests(c.conn(), &run.doc_id)?;
            if digests == before {
                return Ok(Ok(None));
            }
            let read = c.read();
            let now = super::impact::entries_of(&read, &run.doc_id)?;
            let labels = super::impact::labels_of(&run.steps);
            super::impact::steps_changed(&read, &kept_entries, &now, &labels).map(|s| Ok(Some(s)))
        })
    })?;
    open_transaction(ctx.conn())?;

    let found = match after {
        Ok(None) => None,
        Ok(Some(steps)) => Some(Found::Other { steps }),
        Err(why) => Some(Found::Fails { why }),
    };
    let Some(found) = found else {
        rekey_closed_month(ctx, org, period)?;
        // The new mark must make the month current; otherwise a caller that continues while months
        // are kept would try it again and again.
        let row = load_rows(ctx, org)?
            .into_iter()
            .find(|r| r.period == period)
            .ok_or_else(|| Error::internal("пробне перезакриття: місяць зник"))?;
        if !staleness_of(ctx, org, &row)?.is_current() {
            return Err(Error::internal(format!(
                "пробне перезакриття: {period} після нової позначки не актуальний"
            )));
        }
        super::usecases::period_entry(ctx, "TRIAL_KEPT", org, period, Some(Ref::new(doc)), &[])?;
        ctx.notify(AuditEntity::Closing, org, ClosingState::Closed.code());
        return Ok(Outcome::Kept(period));
    };

    let causes = named(&ctx.read(), org, &c)?;
    let program = c.program;
    // The accountant's decision holds while the difference is the one it was made about.
    let kept = program
        && Tried::of(&c.row)?
            .is_some_and(|before| before.kept && before.found.as_ref() == Some(&found));
    let tried = Tried {
        state: c.state,
        causes: causes.clone(),
        program,
        found: Some(found),
        kept,
    };
    keep(ctx, org, period, &tried)?;
    super::usecases::period_entry(ctx, "TRIAL_DIFFERS", org, period, Some(Ref::new(doc)), &[])?;
    // The screens stop saying that the program checks the months.
    ctx.notify(AuditEntity::Closing, org, ClosingState::Closed.code());
    Ok(Outcome::Differs {
        period,
        causes,
        program,
    })
}

/// Fails if the call's transaction is not open: the run and the verdict are written into it, never
/// into the database statement by statement.
fn open_transaction(conn: &Connection) -> Result<()> {
    if conn.is_autocommit() {
        return Err(Error::internal(
            "пробне перезакриття: транзакцію виклику втрачено",
        ));
    }
    Ok(())
}
