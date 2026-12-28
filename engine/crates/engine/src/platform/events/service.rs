//! The event log for an outside service: what `events.since` and `events.ack` do with the consumer
//! the service registered. A consumer belongs to the user that registered it.

use super::consumers::{self, Consumer};
use super::contract::{Event, EventCursor, EventRecord};
use super::log::Page;
use crate::audit::{AuditEntity, AuditEntry};
use crate::ctx::{Actor, ReadCtx, WriteCtx, uncounted};
use crate::error::{Error, Result};
use crate::platform::access::{AccessView, CatAction, DocAction, PermCode};
use crate::platform::ext::delivery;

/// The consumer `code` of the user of `actor`.
fn own(conn: &rusqlite::Connection, code: &str, actor: &Actor) -> Result<Consumer> {
    let consumer = consumers::registered(conn, code)?;
    check_owner(&consumer, actor)?;
    Ok(consumer)
}

fn check_owner(consumer: &Consumer, actor: &Actor) -> Result<()> {
    if consumer.user == Some(actor.user_id) {
        return Ok(());
    }
    Err(Error::field(
        "consumer",
        format!(
            "Споживача подій «{}» зареєстрував інший користувач: візьміть інший код",
            consumer.code
        ),
    ))
}

impl ReadCtx<'_> {
    /// The next events of the caller's consumer `code`: after `from`, or after what it confirmed
    /// last. The events of the objects the caller may not see are left out.
    pub(crate) fn events_of(
        &self,
        code: &str,
        from: Option<EventCursor>,
        limit: usize,
    ) -> Result<Page> {
        let mut consumer = own(self.conn(), code, self.actor())?;
        if from.is_some() {
            consumer.position = from;
        }
        let mut page = consumer.pending(self.conn(), limit, self.stamp())?;

        let access = self.access();
        page.events.retain(|record| visible(access, record));
        Ok(page)
    }

    /// The caller's consumer `code`.
    pub(crate) fn event_consumer(&self, code: &str) -> Result<Consumer> {
        own(self.conn(), code, self.actor())
    }
}

/// Whether the caller may see the object of the event: a document needs `READ`, a card `CHOOSE`
/// (as in `changes.since`).
pub(in crate::platform) fn visible(access: &AccessView, record: &EventRecord) -> bool {
    if access.is_all() {
        return true;
    }
    match &record.event {
        Event::Posted { r#type, .. }
        | Event::Unposted { r#type, .. }
        | Event::Reposted { r#type, .. }
        | Event::Saved { r#type, .. }
        | Event::MarkedForDeletion { r#type, .. }
        | Event::Unmarked { r#type, .. } => {
            access.can_code(&PermCode::document(r#type, DocAction::Read))
        }
        Event::CatalogSaved { r#type, .. } => {
            access.can_code(&PermCode::catalog(r#type, CatAction::Choose))
        }
        Event::PeriodClosed { .. } | Event::PeriodReopened { .. } | Event::Resync => true,
        Event::Unknown => false,
    }
}

impl WriteCtx<'_> {
    /// Registers the consumer `code` for the caller, if it is not registered yet, and records it in
    /// the journal of changes.
    pub(crate) fn register_event_consumer(&mut self, code: &str) -> Result<()> {
        if let Some(known) = consumers::find(self.conn(), code)? {
            return check_owner(&known, self.actor());
        }
        let actor = self.actor();
        consumers::register(self.conn(), code, Some(&actor.user_id), actor, self.stamp())?;
        self.op.event_reader = true;
        self.audit_entry(AuditEntry {
            action: "CREATE",
            entity: AuditEntity::Setting.into(),
            entity_id: format!("events.{code}"),
            object_type: String::new(),
            label: format!("Споживач подій «{code}»"),
            org: None,
            version: None,
            details: serde_json::json!({}),
        })?;
        self.notify(AuditEntity::Settings, format!("events.{code}"), "SAVED");
        Ok(())
    }

    /// Confirms the events through `cursor` for the caller's consumer `code`. The cursor of a
    /// service is not data of the books: moving it is no change of the database for the journal and
    /// the change feed. A service that took the events itself has nothing its webhook failed to
    /// bring, so the failure of the webhook is over too.
    pub(crate) fn confirm_events(&mut self, code: &str, cursor: &EventCursor) -> Result<()> {
        let (conn, actor, now) = (self.conn(), self.actor(), self.stamp());
        own(conn, code, actor)?;
        uncounted(conn, || {
            let consumer = consumers::confirm(conn, code, cursor, actor, now)?;
            if consumer.failures == 0 {
                delivery::failure_over(conn, code)?;
            }
            super::log::purge(conn, now)
        })?;
        self.op.event_reader = true;
        Ok(())
    }
}
