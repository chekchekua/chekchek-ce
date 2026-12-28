//! The event log of the engine: what happened to the books, for whoever keeps something next to
//! them (a module's own book, a CRM, a warehouse system). One log, the table `sys_core_events`,
//! serves every way of listening:
//!
//! * a module of the build handles the events in [`crate::ModuleBuilder::on_event`];
//! * an outside service reads them with `events.since` and confirms them with `events.ack`;
//! * the webhooks of the server send the same [`EventRecord`]s, on the same cursor.
//!
//! **An event and its action are one write.** The writers of the documents, of the cards and of the
//! closing call [`WriteCtx::record_event`](crate::WriteCtx) in the transaction (and the savepoint)
//! of the action, so what rolls the action back rolls back its event, and no event is kept without
//! its action. `seq` is assigned under the write lock of the database, so its order is the order of
//! the commits, and a reader never sees a smaller one appear later.
//!
//! **The log is kept only for its readers.** While the database has no active consumer
//! ([`consumers`]) nothing is recorded: a database without services, a demo database and its
//! seeding pay one cached `SELECT` per action and not a byte of the file. The first consumer opens
//! the log with a `RESYNC` record, which marks the gap before it. So between two records without a
//! `RESYNC` no action is missing.
//!
//! **What a reader is promised.** At least once, in order, after the commit. A consumer whose place
//! in the log is gone (it lagged past the retention, the database was reset, restored or copied) is
//! given [`Event::Resync`]: read everything again, then go on from the cursor that came with it. A
//! kind the reader does not know is skipped ([`Event::Unknown`]), so a new kind of event is an
//! addition to the contract.
//!
//! **What an event does not say.** A backdated change recalculates the cost and the settlements of
//! later documents ([`crate::platform::ledger::cutoff`]): their entries may change without an event
//! of their own. A reader that keeps amounts reads them again from the date of the event on.
//!
//! **Retention.** A row goes once every active consumer has confirmed it, and in any case after
//! [`log::KEEP_DAYS`] or beyond the last [`log::KEEP_ROWS`]; a consumer the purge overtakes is
//! lapsed ([`ConsumerState::Lapsed`]) and no longer holds the log open.

pub mod consumers;
mod contract;
mod delivery;
pub mod log;
pub(in crate::platform) mod service;

pub use consumers::{Consumer, ConsumerState};
pub use contract::{Event, EventCursor, EventRecord, NotACursor};
pub use delivery::{Delivered, EventHandler};
pub(crate) use log::DocState;
