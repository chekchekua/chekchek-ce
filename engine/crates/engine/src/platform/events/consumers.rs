//! The readers of the event log and how far each has got (`sys_core_event_consumers`).
//!
//! A consumer is registered under its code: an outside service by its user ([`register`]), a module
//! of the build as [`of_module`] at its first delivery. A new consumer has no place in the log, so
//! the first thing it reads is a `RESYNC`: read everything, then go on from here. Whoever delivers
//! the events itself (the handlers of the modules, the webhooks) also keeps its failures here
//! ([`note_failure`], [`Consumer::due`]).

use kernel::Id;
use rusqlite::{Connection, OptionalExtension};

use super::contract::{Event, EventCursor};
use super::log;
use crate::Stamp;
use crate::codes::{self, CodeEnum};
use crate::ctx::Actor;
use crate::error::{Error, Result};
use crate::platform::base_meta;
use crate::platform::manifest::ModuleId;
use crate::platform::write_guard::platform_write;

/// Whether the log is kept for a consumer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, crate::CodeEnum)]
pub enum ConsumerState {
    /// The log keeps what the consumer has not confirmed.
    #[value(code = "ACTIVE")]
    Active,
    /// It fell behind the retention: the log is not kept for it until it confirms a cursor again.
    #[value(code = "LAPSED")]
    Lapsed,
}

/// A registered reader of the event log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Consumer {
    pub code: String,
    /// The user an outside service acts as; `None` for a module of the build.
    pub user: Option<Id>,
    pub state: ConsumerState,
    /// What the consumer has confirmed; `None` if it is owed a `RESYNC`.
    pub position: Option<EventCursor>,
    /// The deliveries in a row that failed since the last confirmed event.
    pub failures: u32,
    /// The earliest time of the next delivery after a failure (the text of a [`Stamp`]).
    pub retry_at: Option<String>,
    pub last_error: Option<String>,
}

impl Consumer {
    /// Whether the pause after the last failure is over.
    pub fn due(&self, now: Stamp) -> bool {
        self.retry_at
            .as_ref()
            .is_none_or(|at| *at <= now.to_string())
    }

    /// The end of the pause after the last failure, if it is not over.
    pub fn paused_until(&self, now: Stamp) -> Result<Option<Stamp>> {
        if self.due(now) {
            return Ok(None);
        }
        self.retry_at.as_deref().map(Stamp::parse).transpose()
    }

    /// The next events of the consumer, at most `limit` ([`log::after`]).
    pub fn pending(&self, conn: &Connection, limit: usize, now: Stamp) -> Result<log::Page> {
        let from = match self.state {
            ConsumerState::Active => self.position.as_ref(),
            // Actions may have gone unrecorded since the log was last kept for it.
            ConsumerState::Lapsed => None,
        };
        log::after(conn, from, limit, now)
    }
}

/// The code of the consumer of a module: the `:` keeps it apart from the codes of the services.
pub fn of_module(module: ModuleId) -> String {
    format!("module:{}", module.as_str())
}

/// Whether some consumer reads the log, so the actions are recorded.
pub fn listening(conn: &Connection) -> Result<bool> {
    let listening = conn
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM sys_core_event_consumers WHERE state = ?1)")?
        .query_row([ConsumerState::Active.sql()], |r| r.get(0))?;
    Ok(listening)
}

/// The consumer `code`, if it is registered.
pub fn find(conn: &Connection, code: &str) -> Result<Option<Consumer>> {
    let row = conn
        .prepare_cached(
            "SELECT user_id, state, generation, seq, failures, retry_at, last_error
             FROM sys_core_event_consumers WHERE code = ?1",
        )?
        .query_row([code], |r| {
            Ok((
                r.get::<_, Option<Id>>(0)?,
                codes::read::<ConsumerState>(r, 1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, u32>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
            ))
        })
        .optional()?;
    let Some((user, state, generation, seq, failures, retry_at, last_error)) = row else {
        return Ok(None);
    };
    Ok(Some(Consumer {
        code: code.to_string(),
        user,
        state,
        position: seq.map(|seq| EventCursor::new(generation, seq)),
        failures,
        retry_at,
        last_error,
    }))
}

/// When the consumer `code` last confirmed events; `None` if it has not since its registration.
pub fn confirmed_at(conn: &Connection, code: &str) -> Result<Option<String>> {
    let at = conn
        .prepare_cached(
            "SELECT updated_at FROM sys_core_event_consumers
             WHERE code = ?1 AND updated_at <> created_at",
        )?
        .query_row([code], |r| r.get(0))
        .optional()?;
    Ok(at)
}

/// Registers the consumer `code` of `user` without a place in the log, which starts to be kept for
/// it. A registered one stays as it is.
pub fn register(
    conn: &Connection,
    code: &str,
    user: Option<&Id>,
    by: &Actor,
    now: Stamp,
) -> Result<Consumer> {
    if let Some(known) = find(conn, code)? {
        return Ok(known);
    }
    open_log(conn, by, now)?;
    let generation = base_meta::generation(conn)?;
    platform_write(|| {
        conn.execute(
            "INSERT INTO sys_core_event_consumers(code, user_id, state, generation, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            rusqlite::params![code, user, ConsumerState::Active.sql(), generation, now],
        )
    })?;
    registered(conn, code)
}

/// Before a consumer becomes active: if the log was kept for nobody, a `RESYNC` record marks that
/// the actions before it are missing.
fn open_log(conn: &Connection, by: &Actor, now: Stamp) -> Result<()> {
    if !listening(conn)? {
        log::append(conn, &Event::Resync, by, now)?;
    }
    Ok(())
}

/// The consumer `code`, which must be registered.
pub fn registered(conn: &Connection, code: &str) -> Result<Consumer> {
    find(conn, code)?.ok_or_else(|| {
        Error::not_found(
            "eventConsumer",
            code,
            format!("Споживача подій «{code}» не зареєстровано: викличте events.ack без cursor"),
        )
    })
}

/// Confirms everything through `cursor` for the consumer `code`: its next events are those after
/// it, and its failures are forgotten. A cursor behind the confirmed one changes nothing, so a
/// repeated confirmation is safe. A cursor that is not a place in the log of this database is an
/// error of the field `cursor`.
pub fn confirm(
    conn: &Connection,
    code: &str,
    cursor: &EventCursor,
    by: &Actor,
    now: Stamp,
) -> Result<Consumer> {
    let consumer = registered(conn, code)?;
    let end = log::end(conn)?;
    if cursor.generation() != end.generation() || cursor.seq() > end.seq() {
        return Err(Error::field(
            "cursor",
            "Курсор не з цієї бази (її відновлено, скинуто або скопійовано): прочитайте events.since і підтвердьте курсор, який він поверне",
        ));
    }
    let behind = consumer
        .position
        .as_ref()
        .is_some_and(|p| p.generation() == end.generation() && p.seq() >= cursor.seq());
    if behind {
        return Ok(consumer);
    }
    if consumer.state == ConsumerState::Lapsed {
        open_log(conn, by, now)?;
    }
    platform_write(|| {
        conn.execute(
            "UPDATE sys_core_event_consumers
             SET state = ?2, generation = ?3, seq = ?4, failures = 0, retry_at = NULL,
                 last_error = NULL, updated_at = ?5
             WHERE code = ?1",
            rusqlite::params![
                code,
                ConsumerState::Active.sql(),
                cursor.generation(),
                cursor.seq(),
                now
            ],
        )
    })?;
    registered(conn, code)
}

/// Removes the consumer `code`: the log is no longer kept for it. Returns whether it was there.
pub fn remove(conn: &Connection, code: &str, now: Stamp) -> Result<bool> {
    let removed = platform_write(|| {
        conn.execute(
            "DELETE FROM sys_core_event_consumers WHERE code = ?1",
            [code],
        )
    })?;
    log::purge(conn, now)?;
    Ok(removed > 0)
}

/// The pause after the first failed delivery; it doubles with every next one up to
/// [`LONGEST_PAUSE`].
pub const FIRST_PAUSE: chrono::Duration = chrono::Duration::minutes(1);

/// The longest pause between two deliveries of an event that keeps failing.
pub const LONGEST_PAUSE: chrono::Duration = chrono::Duration::hours(12);

/// The pause after `failures` failed deliveries in a row.
fn pause_after(failures: u32) -> chrono::Duration {
    // Ten doublings of a minute are past the longest pause.
    let doublings = failures.saturating_sub(1).min(10);
    (FIRST_PAUSE * (1 << doublings)).min(LONGEST_PAUSE)
}

/// Records that a delivery to the consumer `code` failed with `error`: its place stays, and the
/// next delivery is due after a pause.
pub fn note_failure(conn: &Connection, code: &str, error: &str, now: Stamp) -> Result<Consumer> {
    let failures = registered(conn, code)?.failures.saturating_add(1);
    platform_write(|| {
        conn.execute(
            "UPDATE sys_core_event_consumers
             SET failures = ?2, retry_at = ?3, last_error = ?4 WHERE code = ?1",
            rusqlite::params![code, failures, now.after(pause_after(failures)), error],
        )
    })?;
    registered(conn, code)
}

/// The failures of the consumer `code` are forgotten and its next delivery is due at once.
pub fn forget_failures(conn: &Connection, code: &str) -> Result<()> {
    platform_write(|| {
        conn.execute(
            "UPDATE sys_core_event_consumers
             SET failures = 0, retry_at = NULL, last_error = NULL WHERE code = ?1",
            [code],
        )
    })?;
    Ok(())
}

/// What the active consumers have confirmed together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Confirmed {
    /// There are no active consumers: nobody waits for any event.
    Nobody,
    /// Some consumer has no place in the log yet, so every event waits.
    Nothing,
    /// All of them have confirmed the events through this one.
    Through(i64),
}

pub(super) fn confirmed(conn: &Connection) -> Result<Confirmed> {
    let (consumers, placed, through): (i64, i64, Option<i64>) = conn
        .prepare_cached(
            "SELECT COUNT(*), COUNT(seq), MIN(seq) FROM sys_core_event_consumers
             WHERE state = ?1",
        )?
        .query_row([ConsumerState::Active.sql()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
    Ok(match through {
        None if consumers == 0 => Confirmed::Nobody,
        Some(seq) if placed == consumers => Confirmed::Through(seq),
        Some(_) | None => Confirmed::Nothing,
    })
}

/// Lapses the active consumers that the purge of the events through `expired` overtakes: those that
/// have not confirmed them and those that have had no place in the log since before `cutoff`.
pub(super) fn lapse(conn: &Connection, expired: i64, cutoff: Stamp) -> Result<()> {
    platform_write(|| {
        conn.execute(
            "UPDATE sys_core_event_consumers SET state = ?1, seq = NULL
             WHERE state = ?2 AND (seq < ?3 OR (seq IS NULL AND updated_at < ?4))",
            rusqlite::params![
                ConsumerState::Lapsed.sql(),
                ConsumerState::Active.sql(),
                expired,
                cutoff
            ],
        )
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pause_doubles_up_to_the_longest() {
        let minutes = |n| pause_after(n).num_minutes();
        assert_eq!([minutes(1), minutes(2), minutes(3)], [1, 2, 4]);
        assert_eq!(minutes(10), 512);
        assert_eq!(pause_after(11), LONGEST_PAUSE);
        assert_eq!(pause_after(u32::MAX), LONGEST_PAUSE);
    }
}
