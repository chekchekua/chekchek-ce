//! Steps 3–5 of a call of a server method: the session, the access, the use case, the password of the
//! server administrator.

use engine::{Actor, App, RpcOutput};
use rpc_kit::{Request, ToWire};
use serde_json::Value;

use crate::auth::{AuthMode, SessionInfo, not_logged_in};
use crate::logging::CallMeta;
use crate::services::Services;
use crate::usecases;
use crate::usecases::Ctx;

use super::engine_path::user_of;
use super::features::After;
use super::handled::Handled;
use super::plan::is_public;
use super::session::resolve_caller_then;
use super::{Dispatch, features, hides_from, note_session, refuse};

/// Steps 3–5 for a server method. A server use case locks the databases it works with itself
/// (`Ctx::with_base` checks the caller's session again under the mutex of the caller's own
/// database). The method's permission in the session's database is checked together with the token,
/// in the same acquisition (`access::session_access`), and the result is reported in the order of
/// the access checks ([`server_call`]).
pub(super) fn server_path(
    d: &Dispatch<'_>,
    request: Request,
    m: &'static usecases::Method,
    activity: bool,
    h: &mut Handled,
    meta: &mut CallMeta,
) -> Option<Value> {
    let (app, sv) = (d.app, d.sv);
    let method = m.name();
    // A call without params has none (JSON-RPC 2.0 §4.2), as `server_call` reads it.
    let params = request.params();
    let resolved = resolve_caller_then(app, sv, d.caller, d.presented, activity, |conn, info| {
        crate::access::session_access(app, m, params, conn, info)
    });
    let (who, checked) = match resolved {
        Ok(Some((who, checked))) => (Some(who), checked.flatten()),
        Ok(None) => (None, None),
        // An agent with an invalid delegated token does not act anonymously.
        Err(e)
            if is_public(app, usecases::Methods::of(sv), method) && !d.presented.is_delegated() =>
        {
            tracing::info!(
                method,
                code = e.code(),
                "токен не дійсний для публічного методу"
            );
            (None, None)
        }
        Err(e) => return refuse(&request, &e),
    };
    if let Some(s) = &who {
        note_session(meta, s);
    }
    if who.is_none()
        && sv.auth.mode() == AuthMode::Required
        && !is_public(app, usecases::Methods::of(sv), method)
    {
        return refuse(&request, &not_logged_in());
    }
    server_call(d, request, m, who.as_ref(), checked, activity, h)
}

/// [`super::engine_path::session_call`] for a method that sets a password ([`After::EndSessionsOnPasswordChange`]):
/// runs the call and ends the user's sessions in one transaction
/// (`usecases::session::changing_password`). If ending them fails, that error is the response and
/// nothing is committed. The user is taken from the call's result, not from its response, so a
/// notification (no `id`, no response) ends the sessions too. A current password is checked first,
/// as an attempt that counts (`usecases::session::check_current_password`).
pub(super) fn password_call(
    app: &App,
    sv: &Services,
    conn: &mut rusqlite::Connection,
    request: Request,
    base: &str,
    actor: &Actor,
    peer: &str,
) -> RpcOutput {
    let (id, method, params) = request.into_parts();
    if let Err(e) = crate::usecases::session::check_current_password(
        app, &sv.auth, conn, base, actor, peer, &params,
    ) {
        return RpcOutput {
            response: rpc_kit::answer(id, Err(e.to_wire())),
            changes: Vec::new(),
        };
    }
    let answer_id = id.clone();
    // The user from the params, in case the result does not name them: a success ends sessions.
    let named = user_of(&params);
    let r = crate::usecases::session::changing_password(app, &sv.auth, conn, base, actor, |conn| {
        match app.call_as(conn, actor, &method, params) {
            Ok((value, changes)) => {
                let user = user_of(&value).or(named);
                let response = rpc_kit::answer(answer_id, Ok(value));
                (RpcOutput { response, changes }, user)
            }
            Err(e) => {
                let response = rpc_kit::answer(answer_id, Err(e.to_wire()));
                let changes = Vec::new();
                (RpcOutput { response, changes }, None)
            }
        }
    });
    r.unwrap_or_else(|e| RpcOutput {
        response: rpc_kit::answer(id, Err(e.to_wire())),
        changes: Vec::new(),
    })
}

/// Steps 4–6 for a server method: access (the `crate::access` key, then the proof), the handler
/// with the proof's params in the context the proof admits ([`Ctx::admit_proof`]), the work after a
/// successful call (the table: [`After::ForgetLiveTokens`]) and the use case's deferred work for
/// [`Handled::run_deferred`].
fn server_call(
    d: &Dispatch<'_>,
    request: Request,
    m: &usecases::Method,
    who: Option<&SessionInfo>,
    checked: Option<crate::access::SessionVerdict>,
    activity: bool,
    h: &mut Handled,
) -> Option<Value> {
    let sv = d.sv;
    // The envelope is checked (`params` are `null` or an object).
    let (id, _, mut params) = request.into_parts();
    let mut ctx = Ctx::for_dispatch(d, who.cloned(), activity);
    // The server administrator's password goes no further than the check: neither the use case nor
    // a log sees it (`crate::server_admin`).
    let given = usecases::take_server_password(&mut params);
    // The method's access, then the agent token: the user's permission is rejected first, the token
    // level after it. An agent, however, is rejected before a server administrator password is
    // checked (no attempt at that password comes from an agent). The call's key carries the params
    // it checked; the handler takes them from the proof.
    let key = if m.ext().access.by_password(given.as_deref()) {
        crate::auth_agents::authorize(who, m)
            .and_then(|()| crate::access::check(&ctx, m, params, given.as_deref(), checked))
    } else {
        crate::access::check(&ctx, m, params, given.as_deref(), checked)
            .and_then(|k| crate::auth_agents::authorize(who, m).map(|()| k))
    };
    let granted = match key {
        Ok(key) => usecases::Granted::from_key(key),
        Err(e) => {
            tracing::info!(method = m.name(), code = e.code(), "помилка RPC");
            return rpc_kit::answer(id, Err(e.to_wire()));
        }
    };
    // What the access granted the call (the server administrator's password) enters the context
    // only from the proof.
    ctx.admit_proof(&granted);
    // The proof's single call: the handler gets the params the access checked.
    let result = granted.run(|_inside, call| call.invoke(&mut ctx));
    if result.is_ok() && m.ext().after == Some(After::ForgetLiveTokens) {
        sv.auth.token_life_changed();
    }
    match result {
        Ok(value) => {
            h.shutdown |= shutdown_of(m, ctx.shutdown_requested);
            if let Some(job) = ctx.deferred {
                let request = h.awaiting(id.as_ref());
                h.deferred.push((request, job));
            }
            rpc_kit::answer(id, Ok(for_whom(sv, m, who, value)))
        }
        Err(e) => {
            tracing::info!(method = m.name(), code = e.code(), "помилка RPC");
            rpc_kit::answer(id, Err(e.to_wire()))
        }
    }
}

/// The response `value` of `m` as the caller `who` gets it: an agent token (stored or delegated)
/// gets it without the fields of the `HiddenFromAgents` row of the table; a person gets it
/// unchanged.
fn for_whom(
    sv: &Services,
    m: &usecases::Method,
    who: Option<&SessionInfo>,
    mut value: Value,
) -> Value {
    if hides_from(sv, who) {
        features::hide(&mut value, m.ext().hidden_from_agents);
    }
    value
}

/// Whether the server stops after a call of `m` whose use case `asked` it to. Only a method on the
/// `DesktopOnly` row of the table can stop it; the flag from any other one is a build defect,
/// logged and not obeyed.
pub(super) fn shutdown_of(m: &usecases::Method, asked: bool) -> bool {
    if asked && !m.ext().desktop_only {
        tracing::error!(
            method = m.name(),
            "юз-кейс без рядка DesktopOnly попросив зупинити сервер: прохання не виконано"
        );
        return false;
    }
    asked
}
