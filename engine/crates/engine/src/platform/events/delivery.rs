//! The delivery of the event log to the modules of the build ([`ModuleBuilder::on_event`]).
//!
//! The server calls [`App::deliver_events`] between the calls of the users, never inside one: a
//! handler cannot reject, delay or roll back the action it hears about. Each event is handled in a
//! transaction of its own, which also moves the cursor of the module, so what a handler writes in
//! this database is written once. What it does outside the database may be repeated, after a crash
//! before the commit or after an error: the handler recognizes a repetition by
//! [`EventRecord::cursor`]. An event that fails stays the next one of its module and is tried again
//! after a pause ([`consumers::note_failure`]); the other modules go on.

use rusqlite::Connection;

use super::consumers;
use super::contract::EventRecord;
use super::log;
use crate::app::{App, ModuleBuilder};
use crate::audit::{AuditKind, OpScope};
use crate::ctx::{Actor, ChangeAuthor, WriteCtx};
use crate::error::{Error, Result};
use crate::platform::manifest::ModuleId;
use crate::platform::stamp::Stamp;
use crate::platform::{acting, change_feed};

/// What a module does with an event. Its code runs as the module on behalf of «Система» and writes
/// through its context; it calls no methods, because nobody's access was checked for it.
pub type EventHandler = dyn Fn(&mut WriteCtx<'_>, &EventRecord) -> Result<()> + Send + Sync;

/// The handlers of the modules, in the order of registration.
#[derive(Default)]
struct Handlers(Vec<(ModuleId, Box<EventHandler>)>);

/// A delivery handles at most this many events of one module, so a module with a long backlog does
/// not keep the others waiting.
const EVENTS_PER_RUN: usize = 200;

impl ModuleBuilder<'_> {
    /// Calls `handler` with every event of the engine ([`super::Event`]) after the action it tells
    /// about is committed: at least once, in order. The first event a module ever gets in a database
    /// is a `RESYNC`: read what there is. An `Err` repeats the event later. A module has one
    /// handler; it skips the kinds it does not know.
    // surface: a module keeps its own book next to the ledger without a hook in the posting
    pub fn on_event(
        &mut self,
        handler: impl Fn(&mut WriteCtx<'_>, &EventRecord) -> Result<()> + Send + Sync + 'static,
    ) -> &mut Self {
        let module = self.id();
        self.app()
            .slot_mut::<Handlers>()
            .0
            .push((module, Box::new(handler)));
        self
    }
}

/// The result of a delivery ([`App::deliver_events`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Delivered {
    /// The events handled.
    pub handled: usize,
    /// The modules whose next event failed.
    pub failed: usize,
    /// Whether a module has more events to handle now.
    pub more: bool,
}

/// How the turn of a module ended.
enum Turn {
    /// Everything is handled, or the pause after a failure is not over.
    Done,
    /// [`EVENTS_PER_RUN`] events are handled and there are more.
    More,
    Failed,
}

/// What happened to the next event of a module.
enum Step {
    Nothing,
    Handled { more: bool },
}

impl App {
    /// Whether a module of the build listens to the events, so the server has something to deliver.
    pub fn listens_to_events(&self) -> bool {
        self.slot::<Handlers>().is_some_and(|h| !h.0.is_empty())
    }

    /// When [`Self::deliver_events`] has something to do in this database: at a moment not later
    /// than the present one, after the pause of a failed event, or, if `None`, not before the next
    /// write.
    pub fn next_delivery(&self, conn: &Connection) -> Result<Option<Stamp>> {
        let now = self.stamp();
        let mut nearest = None;
        for (module, _) in self.slot::<Handlers>().iter().flat_map(|h| &h.0) {
            let turn = self.next_turn(conn, &consumers::of_module(*module), now)?;
            nearest = nearest.into_iter().chain(turn).min();
        }
        Ok(nearest)
    }

    /// Delivers to every listening module the events committed since its last delivery, in short
    /// write transactions of `conn`. The error is of the database, not of a handler: a handler's
    /// error is kept with its consumer and logged.
    pub fn deliver_events(&self, conn: &mut Connection) -> Result<Delivered> {
        acting::refuse_in_module_code("App::deliver_events")?;
        let mut total = Delivered::default();
        let Some(handlers) = self.slot::<Handlers>() else {
            return Ok(total);
        };

        for (module, handler) in &handlers.0 {
            match self.deliver_to(conn, *module, handler.as_ref(), &mut total.handled)? {
                Turn::Done => {}
                Turn::More => total.more = true,
                Turn::Failed => total.failed += 1,
            }
        }

        if total.handled > 0 {
            store::with_immediate(conn, |conn| log::purge(conn, self.stamp()))?;
        }
        Ok(total)
    }

    /// The turn of `module`: its events one by one until the end of the log, [`EVENTS_PER_RUN`] or a
    /// failure. Counts the handled ones in `handled`.
    fn deliver_to(
        &self,
        conn: &mut Connection,
        module: ModuleId,
        handler: &EventHandler,
        handled: &mut usize,
    ) -> Result<Turn> {
        let code = consumers::of_module(module);
        let now = self.stamp();
        if self.next_turn(conn, &code, now)? != Some(now) {
            return Ok(Turn::Done);
        }

        for _ in 0..EVENTS_PER_RUN {
            let step =
                store::with_immediate(conn, |conn| self.deliver_next(conn, module, &code, handler));
            match step {
                Ok(Step::Nothing) => return Ok(Turn::Done),
                Ok(Step::Handled { more }) => {
                    *handled += 1;
                    if !more {
                        return Ok(Turn::Done);
                    }
                }
                Err(e) if e.is_fatal() => return Err(e),
                Err(e) => {
                    self.note_failed_delivery(conn, &code, &e)?;
                    return Ok(Turn::Failed);
                }
            }
        }
        Ok(Turn::More)
    }

    /// When the consumer `code` has something to do: now, or after the pause of its last failure;
    /// `None` until something is written. A read, so an idle delivery takes no write lock.
    fn next_turn(&self, conn: &Connection, code: &str, now: Stamp) -> Result<Option<Stamp>> {
        let Some(consumer) = consumers::find(conn, code)? else {
            return Ok(Some(now));
        };
        if let Some(at) = consumer.paused_until(now)? {
            return Ok(Some(at));
        }

        let next = consumer.pending(conn, 1, now)?;
        Ok((consumer.position.as_ref() != Some(&next.cursor)).then_some(now))
    }

    /// Handles the next event of `module` and moves its cursor, in the open transaction of `conn`.
    fn deliver_next(
        &self,
        conn: &Connection,
        module: ModuleId,
        code: &str,
        handler: &EventHandler,
    ) -> Result<Step> {
        let now = self.stamp();
        let consumer = consumers::register(conn, code, None, Actor::system(), now)?;
        let page = consumer.pending(conn, 1, now)?;
        if consumer.position.as_ref() == Some(&page.cursor) {
            return Ok(Step::Nothing);
        }

        if let Some(record) = page.events.first() {
            self.handle_event(conn, module, handler, record)?;
        }

        consumers::confirm(conn, code, &page.cursor, Actor::system(), now)?;
        // Read again: the handler may have made events itself.
        let more = log::head(conn)? > page.cursor.seq();
        Ok(Step::Handled { more })
    }

    /// Runs `handler` as `module` and everything a call is kept with: the calculators, the rules of
    /// the books, the journal and the change feed.
    fn handle_event(
        &self,
        conn: &Connection,
        module: ModuleId,
        handler: &EventHandler,
        record: &EventRecord,
    ) -> Result<()> {
        let mut ctx = WriteCtx::new(self, conn);
        ctx.begin_op(OpScope {
            method: format!("{}.onEvent", module.as_str()),
            kind: AuditKind::Other,
            title: None,
            params: "{}".into(),
            description: "Обробка події обліку".into(),
            request_id: None,
        });

        ctx.savepoint(|ctx| {
            ctx.as_module(module.as_str(), |ctx| handler(ctx, record))?;
            ctx.run_calculators()?;
            ctx.check_invariants()?;
            ctx.check_change_entities()?;
            // The rows a module writes only into its own tables are not a change of the books.
            if !ctx.changes().is_empty() {
                ctx.audit_op_id()?;
                ctx.audit_notified_changes()?;
            }
            ctx.finish_audit()
        })?;

        let changes = ctx.take_changes();
        change_feed::record(conn, &changes, &ChangeAuthor::from(Actor::system()))
    }

    /// Keeps the failure `error` with the consumer `code`; its event is tried again after a pause.
    fn note_failed_delivery(&self, conn: &mut Connection, code: &str, error: &Error) -> Result<()> {
        let now = self.stamp();
        let noted = store::with_immediate(conn, |conn| {
            // The registration was rolled back with the first event.
            consumers::register(conn, code, None, Actor::system(), now)?;
            consumers::note_failure(conn, code, &error.to_string(), now)
        })?;
        tracing::error!(
            consumer = code,
            failures = noted.failures,
            error = %error,
            "a module did not handle an event"
        );
        Ok(())
    }
}
