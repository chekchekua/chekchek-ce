//! The delivery of the events of the open databases to the webhooks of their services
//! (`engine::ext::delivery`): one periodic job of the queue of the server, [`Sender`].
//!
//! * **At least once, in order.** A parcel is confirmed after a 2xx answer, so a repeated one
//!   begins with the same events with the same `cursor`: the idempotency key of the service.
//! * **No transaction waits for a service.** The parcel is read, then sent with no connection held,
//!   then its outcome is recorded in a transaction of its own.
//! * **A service that hangs** holds one worker of the queue for one request (10 seconds), then
//!   waits for its growing pause. The job belongs to no database, so the work of the users on the
//!   database (closing a year, a repost) goes on meanwhile.
//! * A closed database sends nothing: its events wait in its log until somebody opens it.

use std::time::Duration;

use engine::Stamp;
use engine::ext::delivery::Parcel;
use engine::ext::service::ServiceCode;
use serde_json::json;

use super::address::ServiceUrl;
use super::door::Failure;
use crate::jobs::looks::Looks;
use crate::jobs::{JobEnv, JobKind, Live, Progress, Server, ServiceJob};

/// How often the open databases are looked over.
pub const TICK: Duration = Duration::from_secs(5);
/// The most events of one request.
const PARCEL: usize = 100;
/// When a database that could not be read (an upgrade, a busy file) is looked at again.
const UNREAD_PAUSE: chrono::Duration = chrono::Duration::minutes(1);

/// Sends the events of every open database written since the last look, or with a repeated attempt
/// that is due.
pub struct Sender {
    server: Server,
    tick: Duration,
    looks: Looks,
}

impl Sender {
    pub fn new(server: Server, tick: Duration) -> Sender {
        Sender {
            server,
            tick,
            looks: Looks::default(),
        }
    }
}

impl ServiceJob for Sender {
    fn kind(&self) -> JobKind {
        JobKind::Webhooks
    }

    fn base(&self) -> Option<String> {
        None
    }

    fn run(&mut self, env: &JobEnv<'_>) -> Progress {
        let Some(live) = self.server.live() else {
            return Progress::Done;
        };

        let mut more = false;
        for (id, writes) in self.looks.due(&live.services().pool, now(&live)) {
            if env.stopping() {
                return Progress::Done;
            }
            let again = match round(&live, &id, env) {
                Ok(round) => {
                    more |= round.more;
                    round.again
                }
                Err(e) => {
                    tracing::warn!(base = %id, "події зовнішнім сервісам не надіслано: {e}");
                    Some(now(&live).after(UNREAD_PAUSE))
                }
            };
            self.looks.note(id, writes, again);
        }
        Progress::Again(if more { Duration::ZERO } else { self.tick })
    }
}

/// The moment of the server's clock.
fn now(live: &Live) -> Stamp {
    let at = std::time::UNIX_EPOCH + Duration::from_secs(live.services().now());
    Stamp::at(at.into())
}

/// What one round of a database came to.
struct Round {
    /// A service took its parcel, and there are events after it.
    more: bool,
    /// The nearest repeated attempt.
    again: Option<Stamp>,
}

/// Sends every due parcel of the database `id` once.
fn round(live: &Live, id: &str, env: &JobEnv<'_>) -> Result<Round, engine::Error> {
    let (app, services) = (live.app(), live.services());
    let at = now(live);
    let parcels = services.with_base_read(app, id, |conn| {
        engine::ReadCtx::new(app, conn).webhook_parcels(at, PARCEL)
    })?;
    if parcels.is_empty() {
        let again = next_attempt(live, id)?;
        return Ok(Round { more: false, again });
    }

    let mut more = false;
    for parcel in parcels {
        if env.stopping() {
            break;
        }
        let code = ServiceCode::of_param("service", &parcel.service.code)?;
        let sent = send(live, id, &parcel)?;
        if let Err(Failure(why)) = &sent {
            tracing::warn!(base = %id, service = %code, "події сервісу не доставлено: {why}");
        }
        more |= sent.is_ok() && parcel.more;
        let outcome = sent.map(|()| &parcel.cursor).map_err(|Failure(why)| why);
        services.with_base_write(app, id, |conn| {
            app.record_webhook_attempt(conn, &code, outcome, now(live))
        })?;
    }
    let again = next_attempt(live, id)?;
    Ok(Round { more, again })
}

fn next_attempt(live: &Live, id: &str) -> Result<Option<Stamp>, engine::Error> {
    let app = live.app();
    live.services().with_base_read(app, id, |conn| {
        engine::ReadCtx::new(app, conn).next_webhook_attempt()
    })
}

/// One request with the events of `parcel`, or none if the service may see none of them. No connection of the database is held here.
fn send(live: &Live, id: &str, parcel: &Parcel) -> Result<Result<(), Failure>, engine::Error> {
    if parcel.events.is_empty() {
        return Ok(Ok(()));
    }
    let webhooks = &live.services().webhooks;
    let code = &parcel.service.code;
    let Some(hook) = &parcel.service.webhook else {
        return Ok(Err(Failure("адресу для повідомлень не задано".into())));
    };
    let url = match ServiceUrl::parse(&hook.url) {
        Ok(url) => url,
        Err(why) => return Ok(Err(Failure(why))),
    };
    let Some(secret) = webhooks.sealer().open(id, code, &parcel.sealed)? else {
        return Ok(Err(Failure(
            "секрет підпису належить іншій базі чи іншому комп'ютеру: замініть його".into(),
        )));
    };

    let body = serde_json::to_vec(&json!({
        "kind": "EVENTS",
        "service": code,
        "events": parcel.events,
        "cursor": parcel.cursor,
    }))?;
    let answer = webhooks
        .door()
        .post(&url, &secret, live.services().now(), &body)?;
    Ok(answer.map(drop))
}
