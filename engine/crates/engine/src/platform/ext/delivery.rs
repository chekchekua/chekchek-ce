//! The delivery of events to the webhook of a service: what is to be sent,
//! what an attempt changes, when the attempts stop, and the line «Події не доставлено» of the panel
//! «Потребує уваги». The requests are the server's (`server/src/webhooks`): nothing here leaves the
//! database.
//!
//! A service with a webhook is a consumer of the event log under its own code, so the webhook and
//! `events.since` share one cursor. A failed attempt leaves the cursor and is repeated after a
//! growing pause ([`consumers::note_failure`]) for three days since the first failure. Then the
//! attempts stop until an administrator starts them again
//! ([`WebhookChange`](super::service::WebhookChange)): what the service missed comes then, or
//! `RESYNC` if the log no longer has it.
//!
//! A service learns by its webhook no more than by `events.since`: the events of the objects its
//! roles do not show are left out.

use chrono::{Duration, NaiveDate};
use kernel::Id;
use rusqlite::{Connection, OptionalExtension, params};

use super::service::{Service, ServiceCode, Webhook};
use crate::app::App;
use crate::ctx::{Actor, ReadCtx, WriteCtx};
use crate::error::{Error, Result};
use crate::platform::access::{ADMIN_USERS, Perm};
use crate::platform::api::target::Target;
use crate::platform::events::service::visible;
use crate::platform::events::{EventCursor, EventRecord, consumers, log};
use crate::platform::stamp::Stamp;
use crate::platform::write_guard::platform_write;
use crate::review::{Deadline, DeadlineAction, DeadlineMeta, DeadlineSource, ReviewCtx};

/// How long the attempts go on after the first failure.
const PATIENCE: Duration = Duration::days(3);

/// The events one service is to receive next.
#[derive(Debug, Clone)]
pub struct Parcel {
    pub service: Service,
    /// The secret of the webhook as it is stored; the server opens it.
    pub sealed: String,
    /// Empty if the service may see none of the events through `cursor`: they are confirmed
    /// without a request.
    pub events: Vec<EventRecord>,
    /// Confirms all of `events`.
    pub cursor: EventCursor,
    /// There are events after these.
    pub more: bool,
}

impl ReadCtx<'_> {
    /// The parcels to send at `now`, at most `limit` events each: for every service with an
    /// address that is on, not stopped and not waiting for a repeated attempt.
    pub fn webhook_parcels(&self, now: Stamp, limit: usize) -> Result<Vec<Parcel>> {
        let mut out = Vec::new();
        for service in self.services()? {
            let sending = service
                .webhook
                .as_ref()
                .is_some_and(|w| w.stopped_at.is_none());
            if !sending || service.user.disabled {
                continue;
            }
            let Some(consumer) = consumers::find(self.conn(), &service.code)? else {
                continue;
            };
            let Some(sealed) = self.service_webhook_secret(&service.code)? else {
                continue;
            };
            if !consumer.due(now) {
                continue;
            }
            let mut page = consumer.pending(self.conn(), limit, now)?;
            if !page.events.is_empty() {
                // An event of a later version is not visible either; the cursor passes it.
                let access = self.access_view_of(&service.user.id)?;
                page.events.retain(|record| visible(&access, record));
                out.push(Parcel {
                    service,
                    sealed,
                    events: page.events,
                    cursor: page.cursor,
                    more: page.more,
                });
            }
        }
        Ok(out)
    }

    /// When the nearest repeated attempt is, if one waits.
    pub fn next_webhook_attempt(&self) -> Result<Option<Stamp>> {
        let next: Option<String> = self
            .conn()
            .prepare_cached(
                "SELECT min(c.retry_at) FROM sys_core_event_consumers c
                 JOIN sys_core_services s ON s.code = c.code
                 WHERE s.webhook_url IS NOT NULL AND s.webhook_stopped_at IS NULL",
            )?
            .query_row([], |r| r.get(0))
            .optional()?
            .flatten();
        next.as_deref().map(Stamp::parse).transpose()
    }
}

/// Opens the log of events for the webhook of `service`, or closes it when the webhook is removed.
/// The consumer belongs to the user of the service, so the service may also read the log itself
/// (`events.since`) from the same place.
pub(super) fn listen(ctx: &WriteCtx<'_>, service: &Service, on: bool) -> Result<()> {
    let (conn, now) = (ctx.conn(), ctx.stamp());
    if !on {
        consumers::remove(conn, &service.code, now)?;
        return Ok(());
    }

    let user = Some(&service.user.id);
    let known = consumers::register(conn, &service.code, user, ctx.actor(), now)?;
    if known.user.as_ref() != user {
        return Err(Error::field(
            "service",
            format!(
                "Споживача подій з кодом «{}» зареєстрував інший користувач",
                service.code
            ),
        ));
    }
    consumers::forget_failures(conn, &service.code)
}

impl App {
    /// Records how an attempt to send a parcel at `now` ended, in a short transaction of its own:
    /// the cursor the service took, or why it did not. The place of a service in the log is no data
    /// of the books, so neither the journal nor the change feed tells of it.
    pub fn record_webhook_attempt(
        &self,
        conn: &mut Connection,
        code: &ServiceCode,
        outcome: std::result::Result<&EventCursor, String>,
        now: Stamp,
    ) -> Result<()> {
        store::with_immediate(conn, |conn| {
            let hook = ReadCtx::new(self, conn).ext_service(code.as_str())?.webhook;
            // The webhook was removed while the request ran: nothing waits for its result.
            let (Some(hook), true) = (hook, consumers::find(conn, code.as_str())?.is_some()) else {
                return Ok(());
            };
            match outcome {
                Ok(cursor) => delivered(conn, code, cursor, now),
                Err(why) => failed(conn, code, &hook, &why, now),
            }
        })
    }
}

fn delivered(
    conn: &Connection,
    code: &ServiceCode,
    cursor: &EventCursor,
    now: Stamp,
) -> Result<()> {
    consumers::confirm(conn, code.as_str(), cursor, Actor::system(), now)?;
    failure_over(conn, code.as_str())?;
    log::purge(conn, now)?;
    Ok(())
}

/// The service `code` has the events its webhook failed to bring: the next failure is the first of
/// new three days. Attempts that already stopped wait for an administrator all the same.
pub(in crate::platform) fn failure_over(conn: &Connection, code: &str) -> Result<()> {
    platform_write(|| {
        conn.execute(
            "UPDATE sys_core_services SET webhook_failing_since = NULL
             WHERE code = ?1 AND webhook_failing_since IS NOT NULL
               AND webhook_stopped_at IS NULL",
            [code],
        )
    })?;
    Ok(())
}

/// The next attempt is after a pause; the attempts stop when they fail for three days.
fn failed(
    conn: &Connection,
    code: &ServiceCode,
    hook: &Webhook,
    why: &str,
    now: Stamp,
) -> Result<()> {
    let since = match &hook.failing_since {
        Some(text) => Stamp::parse(text)?,
        None => now,
    };
    let stopped = now.moment() - since.moment() >= PATIENCE;

    consumers::note_failure(conn, code.as_str(), why, now)?;
    platform_write(|| {
        conn.execute(
            "UPDATE sys_core_services
             SET webhook_failing_since = ?2, webhook_stopped_at = ?3 WHERE code = ?1",
            params![code.as_str(), since, stopped.then_some(now)],
        )
    })?;
    Ok(())
}

/// The lines «Події не доставлено» of the panel «Потребує уваги»: one for every service the
/// program stopped sending events to.
pub struct UndeliveredEvents;

/// The code of the source and of its lines.
const UNDELIVERED: &str = "engine.webhook_undelivered";

const SUBJECTS: &[Perm] = &[Perm::special(&ADMIN_USERS)];

impl DeadlineSource for UndeliveredEvents {
    fn meta(&self) -> DeadlineMeta {
        // A delivery is the work of the server on its clock: no accounting scenario has one.
        DeadlineMeta::new(UNDELIVERED, "Події зовнішнім сервісам", SUBJECTS)
            .of_program()
            .tests(&[
                "engine/crates/engine/tests/it/ext_services.rs::after_three_days_the_delivery_stops_and_the_panel_says_so",
            ])
    }

    fn list(
        &self,
        ctx: &ReviewCtx<'_>,
        _org: &Id,
        _from: NaiveDate,
        _to: NaiveDate,
        out: &mut Vec<Deadline>,
    ) -> Result<()> {
        for service in ctx.read().services()? {
            let Some(hook) = service.webhook.filter(|_| !service.user.disabled) else {
                continue;
            };
            let Some(stopped) = hook.stopped_at else {
                continue;
            };
            // The panel lives by the business date, the delivery by the clock: a stop that already
            // happened is never a deadline of the future.
            let day = Stamp::parse(&stopped)?
                .moment()
                .date_naive()
                .min(ctx.read().today());
            let name = &service.user.name;
            let consumer = consumers::find(ctx.read().conn(), &service.code)?;
            let why = match consumer.and_then(|c| c.last_error) {
                Some(why) => format!(": {why}"),
                None => String::new(),
            };
            out.push(
                Deadline::new(
                    UNDELIVERED,
                    DeadlineAction::Other,
                    format!("Події не доставлено сервісу «{name}»"),
                    day,
                )
                .label("Події не доставлено")
                .key(serde_json::json!({"service": service.code}))
                .why(format!(
                    "Програма три доби надсилала події й припинила{why}. Облік від цього не \
                     змінився, але сервіс не знає про нові документи"
                ))
                .fix(
                    "Перевірте, чи сервіс працює, відкрийте його картку («Адміністрування → \
                     Під'єднані сервіси») і натисніть «Спробувати знову»: програма надішле \
                     пропущені події",
                )
                .target(Target::Service {
                    code: service.code.clone(),
                })
                .overdue(),
            );
        }
        Ok(())
    }
}
