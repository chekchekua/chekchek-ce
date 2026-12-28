//! The server's JSON-RPC dispatcher: it answers server-level methods (`infobase.*`,
//! `server.shutdown`, `infobase.template.list`) and passes everything else to `engine::App` on the
//! database named by the request token (the server has no «current base»).
//!
//! In the app mode:
//! * `system.reset` is not available (-32601): a database is wiped only by `infobase.reset`,
//!   confirmed by its name, with a backup;
//! * `system.info.get` also reports the database (`baseId`, `baseName`, `dataDirRelativePath` (only
//!   to this computer), `schemaVersion`, and `absentModules`, the over-ledger modules the database
//!   has seen that the build lacks), never an absolute path with the user name;
//! * without a token, the `Access::Anonymous` methods, the artifacts (`meta.*`, `api.*`,
//!   `rpc.discover`, `system.info.get`; `engine::artifacts`), answer with their view of the build
//!   without any database or connection; other methods get 1007 (the database comes only from the
//!   token).
//!
//! In every mode, a build artifact (`engine::artifacts::Level::Build`) open to everyone or to any
//! logged-in user ([`plan::conn_free`]) is answered from the artifact cache without a database
//! connection, whatever the session. The token's session is still read (for the log, the
//! `system.info.get` response, and rejecting an invalid token), but the artifact is not. A fresh
//! response leaves the dispatcher as a placeholder that the `/rpc` route replaces with the stored
//! bytes (`crate::artifacts`).
//!
//! In every mode `system.info.get` reports on the program: `appVersion`, `build`, `formatEpoch`
//! (the format of the stored data), `releasesUrl` (where new versions are published; `null` in the
//! open build), `bugReports`, `bugReportsVia` and `issuesUrl` (whether this server takes problem
//! reports and where they go, and the public issue tracker when it does not), `bugReportEmail`
//! (where a user emails a report saved to a file) and `mode`, the server profile (`"app"`,
//! `"single"`, `"server"`, `crate::profile`).
//!
//! The message is parsed once, by the `rpc-kit` envelope (the same one as the engine's). What the
//! envelope rejects, including an element that is not a request object (a nested array, a number,
//! an object without a string `method`), is answered before the session and reaches no database;
//! engine methods are called directly through `App::call_as`. A batch is answered item by item in
//! order, as the engine does; RPC errors are logged with only the method and code.
//!
//! **The path of one call** ([`handle_one`]) is a sequence of steps: the envelope and the method
//! (the server registry, then the engine's, [`lookup`]); the dispatcher params; the caller and the
//! session; access, which ends in the `rpc-kit` proof (`crate::access`); the handler with the
//! proof's params, in a call context only the dispatcher builds (`crate::ctx::Ctx`); what the
//! server adds to the response and does after the call; and the deferred work
//! ([`Handled::run_deferred`]). Whatever a method does differently is a row of the «method →
//! feature» table ([`features`]), checked against the registries: the dispatcher names no method
//! outside it (invariant 19).

// Each dispatcher function stays at one level of abstraction.
#![deny(clippy::too_many_lines, clippy::cognitive_complexity)]

mod activity;
mod answer;
mod completion;
mod engine_path;
pub(crate) mod features;
mod handled;
mod hide;
mod plan;
mod server_path;
mod session;
mod standing;
#[cfg(test)]
mod tests;
mod token;
mod trial;

use engine::users::GrantSource;
use engine::{App, Change, Error, RpcOutput};
use rpc_kit::{Id, Item, Message, Request, ToWire, WireError};
use serde_json::Value;

use crate::artifacts::Splice;
use crate::auth::{Caller, SessionInfo};
use crate::logging::CallMeta;
use crate::services::Services;
use crate::usecases;

use engine_path::{engine_path, note_caller};
use hide::{Hidden, hide_secrets, secret_values};
use server_path::server_path;
use session::refusal_before;

pub use activity::{is_activity_call, take_background};
pub use answer::{Fallback, refused, refused_by_token, refused_with};
pub use completion::OF_THE_MACHINE;
pub use handled::Handled;
pub use plan::{
    MAX_BATCH_WRITES, Plan, methods_of, plan, route_of, route_without_session, too_many_writes,
    trial_of,
};
pub use session::resolve_caller;
pub(crate) use session::settle;
pub use standing::{
    MAX_BATCH_WITHOUT_SESSION, QueueWithoutSession, Standing, bound_without_session, live_session,
    queue_without_session, sender, standing,
};
pub use token::{Presented, needs_stored_level, with_stored_level};
pub use trial::{is_dry_run, limit_dry_runs};

/// Handles a raw message from `caller`, whose token decides the database and the user. Runs on the
/// current thread without a queue lease (for tools and tests), so a database is reached through the
/// queue on this thread.
pub fn handle_message_as(app: &App, sv: &Services, text: &str, caller: &Caller) -> Handled {
    let parsed = parse(text);
    let presented = Presented::of(sv, caller);
    if let Some(output) = refusal_before(app, sv, parsed.as_ref(), caller, &presented) {
        return Handled {
            output,
            ..Handled::default()
        };
    }
    let presented = if needs_stored_level(app, sv, parsed.as_ref(), &presented) {
        with_stored_level(app, sv, caller, presented)
    } else {
        presented
    };
    // Apply the dry run limits of an agent token, as `/rpc` does.
    let mut ticket = match limit_dry_runs(app, sv, parsed.as_ref(), &presented, caller, text.len())
    {
        Ok(ticket) => ticket,
        Err(e) => {
            return Handled {
                output: refused_with(app, sv, parsed.as_ref(), &e),
                ..Handled::default()
            };
        }
    };
    let plan = plan(app, sv, parsed.as_ref(), &presented);
    let _held = crate::pool::enter_tool(plan.route);
    if let Some(t) = &mut ticket {
        t.hold();
    }
    handle_parsed_as(app, sv, parsed, caller, &presented)
}

/// A message as the envelope read it: an error for a body that is not JSON (−32700) or an empty
/// batch (−32600).
pub type Parsed = Result<Message, WireError>;

/// The maximum number of requests in one message («Транспорт»): a longer batch gets a single −32600
/// `BATCH_TOO_LARGE`, and none of it runs. The largest legitimate batch is the client's `doc.get`
/// of every document a bank statement import created (`modules/cash/client/lib/features/bank/bank_api.dart`,
/// `loadDocuments`), limited only by the statement fitting into [`crate::MAX_BODY_BYTES`]: ≈ 24 MB
/// of a file in base64, at no less than ≈ 150 bytes a line, is ≈ 160 000 documents. The limit
/// leaves a margin above that and stops a body of millions of cheap elements (6 MB of them produced
/// a 321 MB response and a peak of ≈ 4 GB); elements beyond it are not even parsed into values.
pub const MAX_BATCH_ITEMS: usize = 200_000;

/// The message of a body, read once by the envelope of `rpc-kit`, at most [`MAX_BATCH_ITEMS`]
/// requests.
pub fn parse(text: &str) -> Parsed {
    Message::parse_limited(text, MAX_BATCH_ITEMS)
}

/// A request's method as the lookup found it ([`lookup`]).
#[derive(Debug, Clone, Copy)]
enum Found {
    /// A method in the server registry, in this mode.
    Server(&'static usecases::Method),
    /// An engine method available in this mode.
    Engine,
}

/// Looks a method up, in the server registry first and then in the engine's. `Err` is the rejection
/// of a method this server does not have: −32601 `METHOD_NOT_FOUND`. An engine method that exists
/// only on the single database of `ledgerd serve --db` (its declared mode, the
/// [`features::Feature::ServeOnly`] row) is not available in app mode either: −32601
/// `METHOD_NOT_FOUND` with the row's reason. Every place that answers a method uses this one
/// lookup: a request, an element whose `params` are not an object and a message rejected as a
/// whole.
fn lookup(app: &App, sv: &Services, method: &str) -> Result<Found, WireError> {
    let app_mode = sv.is_app_mode();
    if let Some(m) = usecases::Methods::of(sv).find(app, method, app_mode) {
        return Ok(Found::Server(m));
    }
    if app.rpc_method(method).is_none() {
        return Err(WireError::method_not_found(method));
    }
    match features::serve_only(method) {
        Some(reason) if app_mode => Err(WireError::method_unavailable(reason)),
        Some(_) | None => Ok(Found::Engine),
    }
}

/// [`lookup`] for the answer of the envelope: only whether the method is here.
fn is_here(app: &App, sv: &Services, method: &str) -> Result<(), WireError> {
    lookup(app, sv, method).map(|_| ())
}

/// [`handle_message_as`] for an already parsed message from `caller`, whose token the dispatcher
/// has read as `presented` ([`Presented::of`]), under the lease the caller has entered
/// (`crate::pool::enter`).
pub fn handle_parsed_as(
    app: &App,
    sv: &Services,
    parsed: Parsed,
    caller: &Caller,
    presented: &Presented,
) -> Handled {
    handle_parsed_with(app, sv, parsed, caller, presented, Splice::Inline)
}

/// [`handle_parsed_as`] that either leaves fresh artifact answers as placeholders ([`Splice::Raw`],
/// [`Handled::baked`]) for the `/rpc` route or inlines them.
pub fn handle_parsed_with(
    app: &App,
    sv: &Services,
    parsed: Parsed,
    caller: &Caller,
    presented: &Presented,
    splice: Splice,
) -> Handled {
    let mut h = Handled::default();
    let mut changes = Vec::new();
    let response = match parsed {
        Ok(message) => message
            .respond(|item| handle_logged(app, sv, item, caller, presented, &mut changes, &mut h)),
        Err(e) => Some(rpc_kit::failure(Id::null(), &e)),
    };
    h.output = RpcOutput { response, changes };
    match splice {
        Splice::Inline => {
            crate::artifacts::inline(&mut h.output.response, std::mem::take(&mut h.baked));
        }
        Splice::Raw => crate::artifacts::prepare(&h.baked),
    }
    h
}

/// [`handle_one`] with its [`CallMeta`] pushed to `h.calls`: who made the call, whether it was
/// marked `background`, what it changed (the changes it appended to `changes`).
fn handle_logged(
    app: &App,
    sv: &Services,
    item: Item,
    caller: &Caller,
    presented: &Presented,
    changes: &mut Vec<Change>,
    h: &mut Handled,
) -> Option<Value> {
    let mut meta = CallMeta::default();
    let before = changes.len();
    let d = Dispatch {
        app,
        sv,
        caller,
        presented,
        _sealed: (),
    };
    // The values of the secret params of the request: its answer never shows them.
    let hidden = match &item {
        Item::Request(r) => secret_values(app, sv, r),
        Item::Invalid(_) => Hidden::default(),
    };
    // A secret serialized into the call's response (`engine::usecase::Secret`) marks it, and
    // response compression reads the mark (`crate::compress`).
    let witness = engine::usecase::Witness::start();
    // Why the use case rejected the call (`auth.login`), noted on this thread and read like the
    // witness: discard anything left by an earlier call.
    let _ = crate::logging::take_refusal();
    // What an extension's use case noted for its request's log, recorded the same way.
    let _ = crate::logging::take_notes();
    let _ = crate::logging::take_object();
    let mut response = handle_one(&d, item, changes, h, &mut meta);
    meta.secret = witness.saw_secret();
    meta.refusal = crate::logging::take_refusal();
    meta.notes = crate::logging::take_notes();
    meta.object = crate::logging::take_object();
    if let Some(r) = response.as_mut() {
        hide_secrets(r, &hidden);
    }
    for c in changes.iter().skip(before) {
        meta.count_change(&c.entity, &c.action);
    }
    h.calls.push(meta);
    if response.is_some() {
        h.answered += 1;
    }
    response
}

/// Records whose session a call used: the user, the session, whether a person, an agent or an
/// external service, and the delegation label (a stored token has none).
fn note_session(meta: &mut CallMeta, s: &SessionInfo) {
    meta.user_id = Some(s.user_id.to_string());
    meta.session_id = Some(s.id.clone());
    meta.actor = Some(match &s.grant {
        Some(grant) if grant.service().is_some() => "SERVICE",
        Some(_) => "AGENT",
        None => "PERSON",
    });
    meta.delegation = match s.grant.as_ref().map(|g| &g.source) {
        Some(GrantSource::Delegated { label, .. }) => Some(label.clone()),
        Some(GrantSource::Stored { .. }) | None => None,
    };
}

/// The dispatcher of one request: the application, the services, the caller and its token as the
/// message read it ([`Presented`]: the kind and, for a delegated token, the [`crate::auth_delegated::Verified`] of step 0,
/// the verdict the dispatcher carries from before the plan to every path to the session). Only this
/// module creates one (its field `_sealed` is private), and a server call context is built only
/// from one ([`crate::ctx::Ctx::for_dispatch`]), so the session and the server administrator password in a
/// context come from the dispatcher alone.
pub(crate) struct Dispatch<'a> {
    pub(crate) app: &'a App,
    pub(crate) sv: &'a Services,
    pub(crate) caller: &'a Caller,
    pub(crate) presented: &'a Presented,
    _sealed: (),
}

/// Handles one request: the path of a server call, in this order:
///
/// 1. the envelope and the method, looked up in the server registry and then the engine's
///    ([`envelope_and_method`]); a response given here reads the session only for the log;
/// 2. the dispatcher's params (`background`: a call the client made without the user renews nothing
///    in the session);
/// 3. the caller and the session, 4. the access (the `rpc-kit` proof) and 5. the handler, by the
///    method's registry ([`server_path`], [`engine_path`]);
/// 6. what the server adds to the response and does after the call (the [`features`] table); a use
///    case's deferred work runs after the message ([`Handled::run_deferred`]).
fn handle_one(
    d: &Dispatch<'_>,
    item: Item,
    changes: &mut Vec<Change>,
    h: &mut Handled,
    meta: &mut CallMeta,
) -> Option<Value> {
    let (mut request, found) = match envelope_and_method(d, item) {
        Ok(call) => call,
        Err(answer) => {
            note_caller(d, h, meta);
            return answer;
        }
    };
    // The method this dispatcher runs: the compression of the answer reads it (`crate::compress`).
    meta.method = Some(request.method().to_string());
    // An extension of the server: what it does not let run is refused before anything runs.
    if let Some(answer) = extension_policy(d, &request) {
        return answer;
    }
    let activity = match take_background(request.params_mut()) {
        Ok(background) => {
            meta.background = background;
            is_activity_call(request.method(), background)
        }
        Err(e) => return refuse(&request, &e),
    };
    match found {
        Found::Server(m) => server_path(d, request, m, activity, h, meta),
        // A trial run in a batch element queues for the write connection at the rank of its class
        // (`crate::pool::with_write_rank`), so only a lower-ranked one in progress gives way to it.
        Found::Engine => {
            let rank = match trial_of(d.app, &request) {
                Some(class) => engine::platform::writers::Rank::of(class),
                None => engine::platform::writers::Rank::Write,
            };
            crate::pool::with_write_rank(rank, || {
                engine_path(d, request, activity, changes, h, meta)
            })
        }
    }
}

/// Asks the server's running extensions (`crate::extension`) about a call. If one does not let it
/// run, returns the response: its error, or −32601 for something this server does not offer. `None`
/// lets the call proceed (there are no extensions, or all allow it).
fn extension_policy(d: &Dispatch<'_>, request: &Request) -> Option<Option<Value>> {
    for started in d.sv.extensions() {
        match started
            .hooks
            .decide(d.app, request.method(), request.params(), d.caller)
        {
            crate::extension::Decision::Allow => continue,
            crate::extension::Decision::Refuse(e) => {
                tracing::info!(
                    method = request.method(),
                    extension = started.code,
                    "метод відхилено розширенням сервера"
                );
                return Some(refuse(request, &e));
            }
            crate::extension::Decision::Unavailable(reason) => {
                return Some(request.id().map(|id| {
                    rpc_kit::failure(id.clone(), &WireError::method_unavailable(reason))
                }));
            }
        }
    }
    None
}

/// Whether the fields agents never get are hidden from the responses to `who`: for an agent token,
/// and for everyone on a server where an extension says so
/// (`crate::extension::ExtensionHooks::hides_from_everybody`: other people's addresses and
/// browsers).
fn hides_from(sv: &Services, who: Option<&SessionInfo>) -> bool {
    who.is_some_and(|s| s.grant.is_some())
        || sv
            .extensions()
            .iter()
            .any(|e| e.hooks.hides_from_everybody())
}

/// Step 1: an envelope request and its method. `Err` is the response to what the envelope or the
/// lookup rejected (and it is logged); a notification gets none.
fn envelope_and_method(d: &Dispatch<'_>, item: Item) -> Result<(Request, Found), Option<Value>> {
    let request = match item {
        Item::Request(r) => r,
        Item::Invalid(invalid) => {
            let response = invalid.answer(|method| is_here(d.app, d.sv, method));
            if let Some(method) = invalid.method() {
                log_error(
                    method,
                    response.as_ref().map(|r| &r["id"]),
                    response.as_ref(),
                );
            }
            return Err(response);
        }
    };
    match lookup(d.app, d.sv, request.method()) {
        Ok(found) => Ok((request, found)),
        Err(refusal) => {
            let response = request
                .id()
                .map(|id| rpc_kit::failure(id.clone(), &refusal));
            log_error(
                request.method(),
                response.as_ref().map(|r| &r["id"]),
                response.as_ref(),
            );
            Err(response)
        }
    }
}

/// The error response to `request`, or `None` for a notification (no response is sent).
fn refuse(request: &Request, e: &Error) -> Option<Value> {
    request
        .id()
        .map(|id| rpc_kit::failure(id.clone(), &e.to_wire()))
}

fn log_error(method: &str, id: Option<&Value>, response: Option<&Value>) {
    if let Some(code) = response.and_then(|r| r["error"]["code"].as_i64()) {
        let id = id.map_or_else(|| "null".to_string(), Value::to_string);
        tracing::info!(method, code, id, "помилка RPC");
    }
}
