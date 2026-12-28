//! The types of the events a module and a service receive. They use only `kernel`, `serde`,
//! `schemars` and `chrono`, as the types of `module-sdk` do, so they are part of the contract as
//! they stand. The JSON is flat: `{"kind": "POSTED", "doc": "…", "type": "…", …}`.

// These types have no doc comments on their fields: doc comments go into `rpc.discover`, which is
// at its size budget.

use chrono::NaiveDate;
use kernel::{Id, Period};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

// What happened. `POSTED`, `UNPOSTED`, `REPOSTED`: the document has, no longer has, or has again
// (possibly different) entries; `SAVED`: a draft was written; `MARKED_FOR_DELETION`, `UNMARKED`: its
// deletion mark (a posted document is unposted first, which is an event before it);
// `PERIOD_CLOSED`, `PERIOD_REOPENED`: a month of an organization; `CATALOG_SAVED`: a card was
// created or changed, its deletion mark included; `RESYNC`: events are missing before this one, so
// everything is read again. A kind the reader does not know is `Unknown`: it is skipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(
    tag = "kind",
    rename_all = "SCREAMING_SNAKE_CASE",
    rename_all_fields = "camelCase"
)]
#[non_exhaustive]
pub enum Event {
    Posted {
        doc: Id,
        r#type: String,
        org: Id,
        date: NaiveDate,
    },
    Unposted {
        doc: Id,
        r#type: String,
        org: Id,
        date: NaiveDate,
    },
    Reposted {
        doc: Id,
        r#type: String,
        org: Id,
        date: NaiveDate,
    },
    Saved {
        doc: Id,
        r#type: String,
        org: Id,
        date: NaiveDate,
    },
    MarkedForDeletion {
        doc: Id,
        r#type: String,
        org: Id,
        date: NaiveDate,
    },
    Unmarked {
        doc: Id,
        r#type: String,
        org: Id,
        date: NaiveDate,
    },
    PeriodClosed {
        org: Id,
        month: Period,
    },
    PeriodReopened {
        org: Id,
        month: Period,
    },
    CatalogSaved {
        r#type: String,
        id: Id,
    },
    Resync,
    #[serde(other, skip_serializing)]
    #[schemars(skip)]
    Unknown,
}

// An event as it is delivered (`events.since`, the handler of a module, the body of a webhook).
// `cursor` confirms this event and all before it, and is its idempotency key: a repeated delivery
// has the same one. `by` is the user whose call made it, so a service skips the echo of its own
// writes; it is absent for a `RESYNC` that no call made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EventRecord {
    pub cursor: EventCursor,
    pub at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<Id>,
    pub event: Event,
}

// A place in the event log of one database: `<generation>:<seq>`. A reader keeps it as an opaque
// string.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "String", into = "String")]
#[schemars(with = "String")]
pub struct EventCursor {
    generation: String,
    seq: i64,
}

impl EventCursor {
    pub(crate) fn new(generation: impl Into<String>, seq: i64) -> Self {
        EventCursor {
            generation: generation.into(),
            seq,
        }
    }

    /// The generation of the database the cursor belongs to ([`crate::platform::base_meta`]).
    pub fn generation(&self) -> &str {
        &self.generation
    }

    /// The number of the last event before this place.
    pub fn seq(&self) -> i64 {
        self.seq
    }
}

impl std::fmt::Display for EventCursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.generation, self.seq)
    }
}

impl From<EventCursor> for String {
    fn from(c: EventCursor) -> String {
        c.to_string()
    }
}

/// The text is not a cursor of the event log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotACursor;

impl std::fmt::Display for NotACursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Курсор — рядок, який повернув events.since або events.ack")
    }
}

impl std::error::Error for NotACursor {}

impl std::str::FromStr for EventCursor {
    type Err = NotACursor;

    fn from_str(s: &str) -> Result<Self, NotACursor> {
        let (generation, seq) = s.trim().split_once(':').ok_or(NotACursor)?;
        let seq = seq.parse::<i64>().map_err(|_| NotACursor)?;
        if generation.is_empty() || seq < 0 {
            return Err(NotACursor);
        }
        Ok(EventCursor::new(generation, seq))
    }
}

impl TryFrom<String> for EventCursor {
    type Error = NotACursor;

    fn try_from(s: String) -> Result<Self, NotACursor> {
        s.parse()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_event_is_flat_json_with_its_kind() {
        let doc = Id::new();
        let org = Id::new();
        let e = Event::MarkedForDeletion {
            doc,
            r#type: "trade.sales_invoice".into(),
            org,
            date: NaiveDate::from_ymd_opt(2026, 12, 5).unwrap(),
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(
            v,
            json!({"kind": "MARKED_FOR_DELETION", "doc": doc, "type": "trade.sales_invoice",
                   "org": org, "date": "2026-12-05"})
        );
        assert_eq!(serde_json::from_value::<Event>(v).unwrap(), e);
        let closed = Event::PeriodClosed {
            org,
            month: "2026-11".parse().unwrap(),
        };
        assert_eq!(
            serde_json::to_value(&closed).unwrap(),
            json!({"kind": "PERIOD_CLOSED", "org": org, "month": "2026-11"})
        );
        assert_eq!(
            serde_json::to_value(Event::Resync).unwrap(),
            json!({"kind": "RESYNC"})
        );
    }

    /// A minor version of the contract adds kinds: a reader of this version reads one as
    /// `Unknown`, whatever fields it has, and never writes it.
    #[test]
    fn a_kind_of_a_later_version_is_unknown() {
        let later = json!({"kind": "STOCK_COUNTED", "warehouse": "…", "lines": [1, 2]});
        assert_eq!(
            serde_json::from_value::<Event>(later).unwrap(),
            Event::Unknown
        );
        assert!(serde_json::to_value(Event::Unknown).is_err());
        let schema = serde_json::to_string(&schemars::schema_for!(Event)).unwrap();
        assert!(schema.contains("CATALOG_SAVED") && !schema.contains("UNKNOWN"));
    }

    #[test]
    fn a_cursor_is_read_as_it_is_written() {
        let c = EventCursor::new("5f0c-1", 42);
        assert_eq!(c.to_string(), "5f0c-1:42");
        assert_eq!("5f0c-1:42".parse(), Ok(c));
        for bad in ["", "42", ":42", "a:", "a:-1", "a:x", "a:1:2"] {
            assert_eq!(bad.parse::<EventCursor>(), Err(NotACursor), "{bad}");
        }
    }
}
