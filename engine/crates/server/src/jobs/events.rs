//! The delivery of the events of the open databases to the modules that listen to them
//! (`ModuleBuilder::on_event`): one periodic job of the queue of the server, [`EventDelivery`].
//!
//! The engine decides what is due ([`App::next_delivery`]) and handles it in short transactions
//! ([`App::deliver_events`]). The job only finds the databases where something was written. A closed
//! database waits: its events are handled after somebody opens it.

use std::time::Duration;

use engine::{App, Error, Stamp};

use super::looks::Looks;
use super::{JobEnv, JobKind, Progress, Server, ServiceJob};
use crate::services::Services;

/// How often the open databases are looked over.
pub const TICK: Duration = Duration::from_secs(5);
/// When a database that could not be read (an upgrade, a busy file) is looked at again.
const UNREAD_PAUSE: chrono::Duration = chrono::Duration::minutes(1);

/// Hands the events of every open database written since the last look to the listening modules.
pub struct EventDelivery {
    server: Server,
    tick: Duration,
    looks: Looks,
}

impl EventDelivery {
    pub fn new(server: Server, tick: Duration) -> EventDelivery {
        EventDelivery {
            server,
            tick,
            looks: Looks::default(),
        }
    }
}

impl ServiceJob for EventDelivery {
    fn kind(&self) -> JobKind {
        JobKind::DeliverEvents
    }

    fn base(&self) -> Option<String> {
        None
    }

    fn run(&mut self, env: &JobEnv<'_>) -> Progress {
        let Some(live) = self.server.live() else {
            return Progress::Done;
        };
        let (app, services) = (live.app(), live.services());

        let mut more = false;
        for (id, writes) in self.looks.due(&services.pool, app.stamp()) {
            if env.stopping() {
                return Progress::Done;
            }
            let again = match deliver(app, services, &id) {
                Ok(again) => again,
                Err(e) => {
                    tracing::warn!(base = %id, "події не передано модулям: {e}");
                    Some(app.stamp().after(UNREAD_PAUSE))
                }
            };
            more |= again.is_some_and(|at| at <= app.stamp());
            self.looks.note(id, writes, again);
        }
        Progress::Again(if more { Duration::ZERO } else { self.tick })
    }
}

/// Delivers what is due in the database `id`; the result is when the next delivery is due without a
/// new write. The write connection is taken only for a due event.
fn deliver(app: &App, services: &Services, id: &str) -> Result<Option<Stamp>, Error> {
    let next = |conn: &mut rusqlite::Connection| app.next_delivery(conn);

    let due = services.with_base_read(app, id, next)?;
    if due.is_none_or(|at| at > app.stamp()) {
        return Ok(due);
    }

    services.with_base_write(app, id, |conn| app.deliver_events(conn))?;
    services.with_base_read(app, id, next)
}
