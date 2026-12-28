//! The rows of the event log: writing one in the transaction of its action, reading them from a
//! cursor and removing the old ones.

use kernel::{Id, Period};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use super::consumers;
use super::contract::{Event, EventCursor, EventRecord};
use crate::Stamp;
use crate::ctx::{Actor, WriteCtx};
use crate::document::Document;
use crate::error::{Error, Result};
use crate::platform::base_meta;
use crate::platform::storage::{retention_days, tables};
use crate::platform::write_guard::platform_write;

/// An event is kept for its readers no longer than this many days.
pub const KEEP_DAYS: i64 = retention_days(tables::EVENTS);

/// At most this many last events are kept, however slow a reader is: some 50 MB of the database.
pub const KEEP_ROWS: i64 = 200_000;

/// The purge by age and by count runs once per this many events, in the transaction that writes a
/// `seq` divisible by it.
pub const PURGE_EVERY: i64 = 100;

/// The `sys_core_base_meta` key that holds the highest purged `seq` (absent if nothing has been
/// purged).
const PURGED: &str = "events_purged";

/// What an event says of a document before the change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct DocState {
    pub posted: bool,
    pub marked: bool,
}

impl From<&Document> for DocState {
    fn from(doc: &Document) -> Self {
        DocState {
            posted: doc.is_posted(),
            marked: doc.deletion_mark,
        }
    }
}

impl From<Option<&Document>> for DocState {
    fn from(doc: Option<&Document>) -> Self {
        match doc {
            Some(doc) => doc.into(),
            None => DocState {
                posted: false,
                marked: false,
            },
        }
    }
}

impl Event {
    /// What happened to `doc`, which was `was` before the change: the change of its posting, then
    /// the change of its deletion mark. A change of neither is a save: `SAVED` for a draft,
    /// `REPOSTED` for a posted document.
    pub(crate) fn of_document(was: DocState, doc: &Document) -> Vec<Event> {
        let (id, ty, org, date) = (doc.id, &doc.doc_type, doc.org, doc.date);
        macro_rules! event {
            ($kind:ident) => {
                Event::$kind {
                    doc: id,
                    r#type: ty.clone(),
                    org,
                    date,
                }
            };
        }
        let mark = match (was.marked, doc.deletion_mark) {
            (false, true) => Some(event!(MarkedForDeletion)),
            (true, false) => Some(event!(Unmarked)),
            (true, true) | (false, false) => None,
        };
        let posting = match (was.posted, doc.is_posted()) {
            (false, true) => Some(event!(Posted)),
            (true, false) => Some(event!(Unposted)),
            (true, true) => Some(event!(Reposted)),
            (false, false) if mark.is_none() => Some(event!(Saved)),
            (false, false) => None,
        };
        posting.into_iter().chain(mark).collect()
    }
}

impl WriteCtx<'_> {
    /// Writes `event` into the event log in the transaction of the action it tells about, if the
    /// database has a reader ([`WriteCtx::has_event_reader`]).
    pub(crate) fn record_event(&mut self, event: Event) -> Result<()> {
        self.record_events(vec![event])
    }

    /// [`WriteCtx::record_event`] for the events of one action, in their order.
    pub(crate) fn record_events(&mut self, events: Vec<Event>) -> Result<()> {
        if !self.has_event_reader()? {
            return Ok(());
        }
        let at = self.stamp();
        for event in &events {
            let seq = append(self.conn(), event, self.actor(), at)?;
            if seq % PURGE_EVERY == 0 {
                purge(self.conn(), at)?;
            }
        }
        Ok(())
    }

    /// The month `month` of `org` is closed.
    pub(crate) fn record_period_closed(&mut self, org: &Id, month: Period) -> Result<()> {
        self.record_event(Event::PeriodClosed { org: *org, month })
    }

    /// The closed month `month` of `org` is open again.
    pub(crate) fn record_period_reopened(&mut self, org: &Id, month: Period) -> Result<()> {
        self.record_event(Event::PeriodReopened { org: *org, month })
    }
}

/// Appends `event`, whoever listens; returns its `seq`.
pub(super) fn append(conn: &Connection, event: &Event, by: &Actor, at: Stamp) -> Result<i64> {
    let (kind, data) = stored(event)?;
    // Prepared and dropped inside the flag: the platform never caches a write (write_guard).
    let seq = platform_write(|| {
        conn.query_row(
            "INSERT INTO sys_core_events(at, kind, data, user_id) VALUES (?1, ?2, ?3, ?4)
             RETURNING seq",
            rusqlite::params![at, kind, data, by.user_id],
            |r| r.get(0),
        )
    })?;
    Ok(seq)
}

/// The columns `kind` and `data` of `event`: its JSON without the kind.
fn stored(event: &Event) -> Result<(String, String)> {
    let damaged = || Error::internal(format!("подія без виду: {event:?}"));
    let Value::Object(mut fields) = serde_json::to_value(event)? else {
        return Err(damaged());
    };
    let Some(Value::String(kind)) = fields.remove("kind") else {
        return Err(damaged());
    };
    Ok((kind, Value::Object(fields).to_string()))
}

/// The event of the columns `kind` and `data`.
fn read(kind: String, data: &str) -> Result<Event> {
    let mut event: Value = serde_json::from_str(data)?;
    event["kind"] = Value::String(kind);
    Ok(serde_json::from_value(event)?)
}

/// The number of the last event written, whether still stored or purged; 0 for a database without
/// events.
pub fn head(conn: &Connection) -> Result<i64> {
    let last: Option<i64> = conn
        .prepare_cached("SELECT MAX(seq) FROM sys_core_events")?
        .query_row([], |r| r.get(0))?;
    let purged = purged(conn)?;
    Ok(match last {
        Some(last) => last.max(purged),
        None => purged,
    })
}

/// The number of the last purged event; 0 if nothing has been purged.
pub fn purged(conn: &Connection) -> Result<i64> {
    let stored: Option<String> = conn
        .prepare_cached("SELECT value FROM sys_core_base_meta WHERE key = ?1")?
        .query_row([PURGED], |r| r.get(0))
        .optional()?;
    let Some(text) = stored else {
        return Ok(0);
    };
    text.parse().map_err(|_| {
        Error::internal(format!(
            "«{PURGED}» у sys_core_base_meta не є числом: {text}"
        ))
    })
}

/// The end of the log of the database of `conn`.
pub fn end(conn: &Connection) -> Result<EventCursor> {
    Ok(EventCursor::new(base_meta::generation(conn)?, head(conn)?))
}

/// Events in the order they are handled, and the cursor that confirms them all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub events: Vec<EventRecord>,
    pub cursor: EventCursor,
    /// Whether the log goes on after `cursor`.
    pub more: bool,
}

/// The events after `from`, at most `limit`. The page is one `RESYNC` with the cursor of the end of
/// the log if `from` is `None` or is not a place in the log: it is before the last purge, after the
/// last event, or in another database. The kinds this build does not know are left out of the page
/// but not of its cursor.
pub fn after(
    conn: &Connection,
    from: Option<&EventCursor>,
    limit: usize,
    now: Stamp,
) -> Result<Page> {
    let end = end(conn)?;
    let resumable = |c: &&EventCursor| -> Result<bool> {
        Ok(c.generation() == end.generation() && c.seq() <= end.seq() && c.seq() >= purged(conn)?)
    };
    let from = match from {
        Some(c) if resumable(&c)? => c,
        Some(_) | None => return Ok(resync(end, now)),
    };

    let mut stmt = conn.prepare_cached(
        "SELECT seq, at, kind, data, user_id FROM sys_core_events
         WHERE seq > ?1 ORDER BY seq LIMIT ?2",
    )?;
    let limit = i64::try_from(limit).map_err(Error::internal)?;
    let rows = stmt.query_map([from.seq(), limit], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, Id>(4)?,
        ))
    })?;

    let mut events = Vec::new();
    let mut cursor = from.clone();
    for row in rows {
        let (seq, at, kind, data, by) = row?;
        cursor = EventCursor::new(end.generation(), seq);
        let event = read(kind, &data)?;
        if event != Event::Unknown {
            events.push(EventRecord {
                cursor: cursor.clone(),
                at,
                by: Some(by),
                event,
            });
        }
    }

    Ok(Page {
        events,
        more: cursor.seq() < end.seq(),
        cursor,
    })
}

/// The page of a reader without a place in the log, which ends at `end`.
fn resync(end: EventCursor, now: Stamp) -> Page {
    Page {
        events: vec![EventRecord {
            cursor: end.clone(),
            at: now.to_string(),
            by: None,
            event: Event::Resync,
        }],
        cursor: end,
        more: false,
    }
}

/// Removes the beginning of the log that every active consumer has confirmed, that is older than
/// [`KEEP_DAYS`] as of `now`, or that is beyond the last [`KEEP_ROWS`], whichever reaches further.
/// Lapses the consumers it overtakes. Returns the number of rows removed.
pub fn purge(conn: &Connection, now: Stamp) -> Result<usize> {
    purge_with(
        conn,
        now.before(chrono::Duration::days(KEEP_DAYS)),
        KEEP_ROWS,
    )
}

/// [`purge`] with its own bounds: the events before `cutoff` and those beyond the last `keep`.
pub fn purge_with(conn: &Connection, cutoff: Stamp, keep: i64) -> Result<usize> {
    // The rows are written in the order of time, so the old ones are the beginning of the log: the
    // search stops at the first row that is kept.
    let first_kept: Option<i64> = conn
        .prepare_cached("SELECT seq FROM sys_core_events WHERE at >= ?1 ORDER BY seq LIMIT 1")?
        .query_row([cutoff], |r| r.get(0))
        .optional()?;
    let last: Option<i64> = conn
        .prepare_cached("SELECT MAX(seq) FROM sys_core_events")?
        .query_row([], |r| r.get(0))?;
    let by_age = first_kept.map(|seq| seq - 1).or(last);
    let by_count = last.map(|seq| seq - keep);
    if let Some(expired) = by_age.into_iter().chain(by_count).max() {
        consumers::lapse(conn, expired, cutoff)?;
    }
    let through = match consumers::confirmed(conn)? {
        consumers::Confirmed::Nobody => Some(head(conn)?),
        consumers::Confirmed::Nothing => None,
        consumers::Confirmed::Through(seq) => Some(seq),
    };
    remove(
        conn,
        through.into_iter().chain(by_age).chain(by_count).max(),
    )
}

/// Removes the events through `through` and remembers it as purged.
fn remove(conn: &Connection, through: Option<i64>) -> Result<usize> {
    let Some(through) = through else {
        return Ok(0);
    };
    let removed =
        platform_write(|| conn.execute("DELETE FROM sys_core_events WHERE seq <= ?1", [through]))?;
    if removed > 0 {
        base_meta::put(conn, PURGED, &through.to_string())?;
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn kinds(was: (bool, bool), now: (bool, bool)) -> Vec<String> {
        let date = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let mut doc = Document::new("test.doc", Id::new(), date);
        if now.0 {
            doc.status = crate::document::DocStatus::Posted;
        }
        doc.deletion_mark = now.1;
        let was = DocState {
            posted: was.0,
            marked: was.1,
        };
        Event::of_document(was, &doc)
            .iter()
            .map(|e| stored(e).unwrap().0)
            .collect()
    }

    #[test]
    fn the_events_of_a_document_say_what_changed() {
        let (draft, posted, marked) = ((false, false), (true, false), (false, true));
        assert_eq!(kinds(draft, draft), ["SAVED"]);
        assert_eq!(kinds(draft, posted), ["POSTED"]);
        assert_eq!(kinds(posted, posted), ["REPOSTED"]);
        assert_eq!(kinds(posted, draft), ["UNPOSTED"]);
        assert_eq!(kinds(draft, marked), ["MARKED_FOR_DELETION"]);
        assert_eq!(kinds(posted, marked), ["UNPOSTED", "MARKED_FOR_DELETION"]);
        assert_eq!(kinds(marked, draft), ["UNMARKED"]);
        assert_eq!(kinds(marked, marked), ["SAVED"]);
    }
}
