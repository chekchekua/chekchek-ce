//! External services: the third way to connect a module (a program in any language that calls the
//! public JSON-RPC methods), besides the modules of the build and the plugins.
//!
//! * **Registration** ([`service`]): an administrator registers a service by its code. The service
//!   is a user of the kind «Сервіс» with its own token (the mechanism of the agent tokens,
//!   [`crate::users`]) and the roles the administrator gives it; its operations in the journal of
//!   changes carry the mark `SERVICE` («через сервіс …»). Whatever its roles are, a service declares
//!   its own fields and reads its own place in the log of events.
//! * **What the administrator sees** ([`state`]): the key, the roles and the delivery of a service.
//! * **Its fields and actions** ([`defs`]): the service declares fields in the header and in the
//!   rows of a document type and on the card of a catalog, and buttons of a document
//!   (`ext.define`, `ext.list`, `ext.remove`). The declaration is data in the database
//!   (`sys_core_ext_defs`), not code.
//! * **The values** ([`values`]) are stored with the document or the card, under the key
//!   `ext.<service>.<field>`, and are checked against the declaration when it is saved. A posting
//!   gets the document without them, so the books never depend on a service.
//! * **Calls to a service** ([`outbound`]) are made by the server alone, and never from inside a
//!   transaction: neither a posting nor a step of the closing can wait for a service, or give a
//!   different result because the service is gone.
//! * **The events** ([`delivery`]) go to the webhook of a service from the event log
//!   ([`crate::platform::events`]), after the commit and in the background.
//! * **A database restored from a copy** ([`standing`]) keeps of its services what an administrator
//!   has withdrawn since the copy was made.

pub mod defs;
pub mod delivery;
pub mod outbound;
pub mod service;
pub mod standing;
pub mod state;
pub mod tables;
pub mod values;
