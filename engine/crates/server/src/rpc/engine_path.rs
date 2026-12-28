//! Steps 3–5 of a call of an engine method: the session, the call on the database of the token, an
//! artifact without a database.

use engine::{Actor, App, Change, Error, RpcOutput};
use rpc_kit::{Request, ToWire};
use serde_json::Value;

use crate::auth::{AuthMode, Caller, SINGLE_BASE, not_logged_in};
use crate::logging::CallMeta;
use crate::services::Services;
use crate::usecases;

use super::completion::complete;
use super::features::After;
use super::handled::{Handled, Later, LaterAnswer};
use super::plan::{conn_free, is_metadata, is_public};
use super::server_path::password_call;
use super::session::{in_session, peek_caller, resolve_caller_then};
use super::{Dispatch, features, log_error, note_session, refuse};

/// Steps 3–6 for an engine method: the session check and the call in one acquisition of the
/// database mutex (the engine checks access itself, `App::call_as`), then what the server adds to
/// the response ([`complete`]).
#[expect(
    clippy::expect_used,
    reason = "the call is taken once: by the session closure when it runs `f`, or by the branch that follows it when `f` did not run (`in_session` is `Ok(None)` or an error only then: `settle` fails only for an ending session, whose `f` does not run)"
)]
pub(super) fn engine_path(
    d: &Dispatch<'_>,
    request: Request,
    activity: bool,
    changes: &mut Vec<Change>,
    h: &mut Handled,
    meta: &mut CallMeta,
) -> Option<Value> {
    let (app, sv, caller) = (d.app, d.sv, d.caller);
    if conn_free(app, request.method()) {
        return artifact_path(d, request, activity, h, meta);
    }
    let method = request.method().to_string();
    meta.hold = app.rpc_method(&method).map(|m| m.ext().hold());
    meta.trial = app
        .rpc_method(&method)
        .is_some_and(|m| m.ext().trial.is_some());
    // Discard what an earlier call left on this thread.
    let _ = engine::platform::steps::take_call_hold();
    let id_for_log = request.id().map(|id| id.as_value().clone());
    // Check the session and make the call in one acquisition of the database mutex.
    let mut slot = Some(request);
    let outcome = in_session(app, sv, caller, d.presented, activity, |conn, s| {
        let request = slot.take().expect("the call runs once");
        session_call(app, sv, conn, request, &s.base, &s.actor(), &caller.peer)
    });
    // A call that posted a document of a heavy type is judged by that class (`Hold::Heavy`): the
    // log of the requests checks `writeHoldMs` against it.
    if let Some(widened) = engine::platform::steps::take_call_hold() {
        meta.hold = meta.hold.map(|h| h.wider(widened));
    }
    let (who, mut response) = match outcome {
        Ok(Some((s, (mut out, later)))) => {
            changes.append(&mut out.changes);
            h.keep(later);
            note_session(meta, &s);
            (Some(s), out.response)
        }
        Ok(None) => {
            let request = slot.take().expect("not run without a token");
            if sv.auth.mode() == AuthMode::Required
                && !is_public(app, usecases::Methods::of(sv), &method)
            {
                return refuse(&request, &not_logged_in());
            }
            (None, anonymous_call(app, sv, caller, request, changes, h))
        }
        // An agent with an invalid delegated token does not act anonymously.
        Err(e)
            if is_public(app, usecases::Methods::of(sv), &method)
                && !d.presented.is_delegated() =>
        {
            tracing::info!(
                method,
                code = e.code(),
                "токен не дійсний для публічного методу"
            );
            let request = slot.take().expect("not run with an invalid token");
            (None, anonymous_call(app, sv, caller, request, changes, h))
        }
        Err(e) => {
            let request = slot.take().expect("not run with an invalid token");
            return refuse(&request, &e);
        }
    };
    if let Some(completion) = features::completion(&method) {
        complete(d, completion, who.as_ref(), &mut response);
    }
    log_error(&method, id_for_log.as_ref(), response.as_ref());
    response
}

/// An engine call through [`App::call_as`], returning its response and changes.
fn engine_call(
    app: &App,
    conn: &mut rusqlite::Connection,
    request: Request,
    actor: &Actor,
) -> RpcOutput {
    let (id, method, params) = request.into_parts();
    let (outcome, changes) = match app.call_as(conn, actor, &method, params) {
        Ok((value, changes)) => (Ok(value), changes),
        Err(e) => (Err(e.to_wire()), Vec::new()),
    };
    // A notification gets no response, but its changes are still reported (for the log).
    RpcOutput {
        response: rpc_kit::answer(id, outcome),
        changes,
    }
}

/// [`engine_call`] on database `base`. An answer that the call left for after its commit (a
/// document, a command receipt) is completed after the lease if the message holds the database's
/// write connection ([`LaterAnswer`]; meanwhile the request gets a stand-in that the dispatcher
/// replaces), and otherwise immediately on the same connection. A read's export of personal data is
/// recorded after the lease, on the writer, before the file is handed out (`Receipt::File`), so the
/// read itself never takes the writer for it.
fn engine_call_later(
    app: &App,
    conn: &mut rusqlite::Connection,
    request: Request,
    base: &str,
    actor: &Actor,
) -> (RpcOutput, Vec<LaterAnswer>) {
    let holds_write = crate::pool::holds_write(base);
    let (id, method, params) = request.into_parts();
    let mut later = Vec::new();
    let (outcome, changes) = match app.call_as_later(conn, actor, &method, params) {
        Ok(called) => {
            if let Some(export) = called.export {
                later.push(LaterAnswer {
                    id: id.clone(),
                    base: base.to_string(),
                    actor: actor.clone(),
                    work: Later::Export(export),
                });
            }
            // A long write has started: its steps run after the message, on the server queue, one
            // transaction each. This applies to an element of a writing batch too, which holds no
            // message lease (its own lease ends with the element): if the task ran to completion
            // here, on the element's connection, it would hold the database's writer from its first
            // step to its last. Every message dispatcher completes it (`AppState::dispatch_as`,
            // `AppState::dispatch_blocking`).
            if let Some(job) = engine::platform::steps::pending(&called.answer) {
                // A computation in parts answers with its task immediately: the caller follows it,
                // so no request stays open while a whole period is checked.
                let work = if app.computes(&method) {
                    Later::Started(job)
                } else {
                    Later::Job(job)
                };
                later.push(LaterAnswer {
                    id: id.clone(),
                    base: base.to_string(),
                    actor: actor.clone(),
                    work,
                });
                let outcome = Ok(called.answer);
                let changes = called.changes;
                let output = RpcOutput {
                    response: rpc_kit::answer(id, outcome),
                    changes,
                };
                return (output, later);
            }
            match engine::usecase::PendingAnswer::of(&called.answer) {
                Ok(Some(pending)) if holds_write => {
                    later.push(LaterAnswer {
                        id: id.clone(),
                        base: base.to_string(),
                        actor: actor.clone(),
                        work: Later::Answer(pending),
                    });
                    (Ok(called.answer), called.changes)
                }
                Ok(Some(pending)) => match app.complete_answer(conn, actor, &pending) {
                    Ok(answer) => (Ok(answer), called.changes),
                    Err(e) => (Err(e.to_wire()), called.changes),
                },
                Ok(None) => (Ok(called.answer), called.changes),
                Err(e) => (Err(e.to_wire()), called.changes),
            }
        }
        Err(e) => (Err(e.to_wire()), Vec::new()),
    };
    let output = RpcOutput {
        response: rpc_kit::answer(id, outcome),
        changes,
    };
    (output, later)
}

/// Calls the engine as `actor` on `conn` of database `base` (its mutex held). A user disabled by
/// this call loses their sessions in the same acquisition (the [`After::EndSessionsOfUser`] row of
/// the table). `peer` is the address the call came from.
fn session_call(
    app: &App,
    sv: &Services,
    conn: &mut rusqlite::Connection,
    request: Request,
    base: &str,
    actor: &Actor,
    peer: &str,
) -> (RpcOutput, Vec<LaterAnswer>) {
    let after = features::after(request.method());
    if after == Some(After::EndSessionsOnPasswordChange) {
        return (
            password_call(app, sv, conn, request, base, actor, peer),
            Vec::new(),
        );
    }
    let disables = after == Some(After::EndSessionsOfUser);
    // A write that may invalidate a token clears the memory of live tokens after its commit on its
    // own: its writer signals this and the connection's lease picks it up (`crate::auth::life`). A
    // method that disables a user is answered in full, because its result names the user.
    let (out, later) = if disables {
        (engine_call(app, conn, request, actor), Vec::new())
    } else {
        engine_call_later(app, conn, request, base, actor)
    };
    let disabled = disables.then(|| result_user(&out)).flatten();
    if let Some(user) = disabled
        && let Err(e) = crate::usecases::session::end_user_sessions_on(
            app,
            &sv.auth,
            conn,
            base,
            &user,
            None,
            "USER_DISABLED",
            actor,
        )
    {
        tracing::warn!(
            base,
            "сеанси вимкненого користувача не завершено коректно: {e}"
        );
    }
    (out, later)
}

/// The user `{id}` in a successful call's response.
fn result_user(out: &RpcOutput) -> Option<engine::kernel::Id> {
    out.response
        .as_ref()
        .and_then(|r| r.get("result"))
        .and_then(user_of)
}

/// The user `id` of a value (a result, the params): none when it is not one.
pub(super) fn user_of(v: &Value) -> Option<engine::kernel::Id> {
    v["id"]
        .as_str()
        // saturate(input): the value comes from this call's params (the method checks them, 1001)
        // or from the server's own response, and text that is not an id names no user to record
        .and_then(|id| engine::kernel::Id::parse(id).ok())
}

/// A call of the engine without a session: on the one database of `ledgerd serve` as «Система»
/// (login optional), or (app mode) a metadata call answered from the artifacts of the build,
/// without a database; any other call of the app mode is 1007 — the database comes only from the
/// token. Only a request the envelope let through gets here.
fn anonymous_call(
    app: &App,
    sv: &Services,
    caller: &Caller,
    request: Request,
    changes: &mut Vec<Change>,
    h: &mut Handled,
) -> Option<Value> {
    let id = request.id().cloned();
    let fail = |e: &Error| id.clone().map(|id| rpc_kit::failure(id, &e.to_wire()));
    if !sv.is_app_mode() {
        return match sv.with_base(app, SINGLE_BASE, |conn| {
            Ok(session_call(
                app,
                sv,
                conn,
                request,
                SINGLE_BASE,
                Actor::system(),
                &caller.peer,
            ))
        }) {
            Ok((mut out, later)) => {
                changes.append(&mut out.changes);
                h.keep(later);
                out.response
            }
            Err(e) => fail(&e),
        };
    }
    // This serves the build view of an artifact open to everybody, which needs no database and no
    // connection.
    if is_metadata(app, request.method()) && app.artifact_level(request.method()).is_some() {
        return artifact_answer(app, request, h);
    }
    fail(&not_logged_in())
}

/// The response from the artifact of `request` without a database, that is, its build view
/// (`App::serve_artifact`). A fresh value goes into a placeholder of `h` ([`crate::artifacts`]);
/// for a method whose response the server completes ([`features::completion`]), the value itself is
/// returned.
fn artifact_answer(app: &App, request: Request, h: &mut Handled) -> Option<Value> {
    let (id, method, params) = request.into_parts();
    let served = match app.serve_artifact(&method, params) {
        Some(Ok(served)) => served,
        Some(Err(e)) => return rpc_kit::answer(id, Err(e.to_wire())),
        None => return rpc_kit::answer(id, Err(Error::MethodNotFound(method).to_wire())),
    };
    let value = if features::completion(&method).is_some() {
        served.into_value()
    } else {
        crate::artifacts::placeholder(&mut h.baked, served)
    };
    rpc_kit::answer(id, value.map_err(|e| e.to_wire()))
}

/// Steps 3–6 for a build artifact ([`conn_free`]): the token's session is read as for any call (for
/// the log, response completion and rejecting an invalid token or a call that needs a login), and
/// the artifact is served from the artifact cache without a database connection.
fn artifact_path(
    d: &Dispatch<'_>,
    request: Request,
    activity: bool,
    h: &mut Handled,
    meta: &mut CallMeta,
) -> Option<Value> {
    let (app, sv) = (d.app, d.sv);
    let method = request.method().to_string();
    let id_for_log = request.id().map(|id| id.as_value().clone());
    let anonymous = app
        .rpc_method(&method)
        .is_some_and(|m| m.ext().access.is_anonymous());
    let who = match resolve_caller_then(app, sv, d.caller, d.presented, activity, |_, _| ()) {
        Ok(found) => found.map(|(s, _)| s),
        // An agent with an invalid delegated token does not act anonymously.
        Err(e) if anonymous && !d.presented.is_delegated() => {
            tracing::info!(
                method,
                code = e.code(),
                "токен не дійсний для публічного методу"
            );
            None
        }
        Err(e) => return refuse(&request, &e),
    };
    if let Some(s) = &who {
        note_session(meta, s);
    }
    // Without a session, a call that needs a login is rejected as on the engine path (the single
    // database of `serve` answers as «Система» when login is optional).
    let needs_login = (sv.auth.mode() == AuthMode::Required || sv.is_app_mode()) && !anonymous;
    if who.is_none() && needs_login {
        return refuse(&request, &not_logged_in());
    }
    let mut response = artifact_answer(app, request, h);
    if let Some(completion) = features::completion(&method) {
        complete(d, completion, who.as_ref(), &mut response);
    }
    log_error(&method, id_for_log.as_ref(), response.as_ref());
    response
}

/// Records the caller's session in the request log for an element the dispatcher answered before
/// checking the session: the user, session and kind. Read once per message by [`peek_caller`]; an
/// invalid or ended token names nobody.
pub(super) fn note_caller(d: &Dispatch<'_>, h: &mut Handled, meta: &mut CallMeta) {
    if d.caller
        .token
        .as_deref()
        .is_none_or(|t| t.trim().is_empty())
    {
        return;
    }
    if h.logged_caller.is_none() {
        h.logged_caller = Some(peek_caller(d.app, d.sv, d.caller, d.presented));
    }
    if let Some(Some(s)) = &h.logged_caller {
        note_session(meta, s);
    }
}
