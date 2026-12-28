//! The session of a call: the token checked in its database, renewed by what the user does, and kept
//! to the end of the call.

use engine::users::GrantSource;
use engine::{App, Error, RpcOutput};
use rpc_kit::{Message, WireError};

use crate::auth::{Bearer, Caller, Checked, SessionInfo, SessionWrite, bearer, not_logged_in};
use crate::services::Services;

use super::answer::{refused, refused_by_token};
use super::standing::{Standing, bound_without_session, live_session, standing};
use super::token::Presented;

/// The rejection of a message from `caller` before it runs, decided on the current thread: it is
/// over the limit without a live session, or gets 1009 because the token's database cannot tell the
/// session right now. For tools and tests ([`super::handle_message_as`]); the server makes the same
/// decision in `AppState::dispatch_logged`, reading the database on a blocking thread.
pub(super) fn refusal_before(
    app: &App,
    sv: &Services,
    msg: Result<&Message, &WireError>,
    caller: &Caller,
    presented: &Presented,
) -> Option<RpcOutput> {
    // An unreadable message is answered as it is.
    let Ok(message) = msg else {
        return None;
    };
    // A delegated token rejected by step 0: the whole message is rejected without opening a
    // database.
    if let Some(e) = presented.refusal() {
        return Some(refused_by_token(message, || refused(app, sv, msg, e)));
    }
    let without = match standing(app, sv, msg, caller) {
        Standing::Free => false,
        Standing::WithoutSession => true,
        Standing::Unknown => match live_session(app, sv, caller) {
            Ok(live) => !live,
            Err(e) => return Some(refused(app, sv, msg, &e)),
        },
    };
    if without {
        bound_without_session(message)
    } else {
        None
    }
}

/// The session of the caller's token: `Ok(None)` without a token, error 1007 for a token that is
/// not, or is no longer, valid. The database is the token's prefix; `activity` means the call
/// renews `last_seen_at` ([`super::activity::is_activity`]). The check only reads (on a read connection unless the
/// request holds the write one). `last_seen_at` is a service write «if free», and ending an idle
/// session is a write through the queue that the response does not wait for.
pub fn resolve_caller(
    app: &App,
    sv: &Services,
    caller: &Caller,
    activity: bool,
) -> Result<Option<SessionInfo>, Error> {
    let presented = Presented::of(sv, caller);
    resolve_caller_then(app, sv, caller, &presented, activity, |_, _| ())
        .map(|r| r.map(|(info, _)| info))
}

/// [`resolve_caller`] for the token `presented` that, after a valid token, also runs `f` on the
/// same connection of the session's database in the same acquisition (a session that is ending does
/// not run it: `None`). So checking a server method's permission in that database
/// (`access::session_access`) costs no separate acquisition.
pub fn resolve_caller_then<T>(
    app: &App,
    sv: &Services,
    caller: &Caller,
    presented: &Presented,
    activity: bool,
    f: impl FnOnce(&rusqlite::Connection, &SessionInfo) -> T,
) -> Result<Option<(SessionInfo, Option<T>)>, Error> {
    let Some(token) = caller.token.as_deref().filter(|t| !t.trim().is_empty()) else {
        return Ok(None);
    };
    if let Some(e) = presented.refusal() {
        return Err(e.clone());
    }
    let Some(base) = presented.base() else {
        return Err(not_logged_in());
    };
    let checked = sv.with_base_read(app, base, |conn| {
        let checked = check_token(app, sv, conn, presented, token, caller, activity)?;
        let out = match checked.write {
            Some(SessionWrite::End(_)) => None,
            None | Some(SessionWrite::Seen) => Some(f(conn, &checked.info)),
        };
        Ok((checked, out))
    });
    match checked {
        Ok((checked, out)) => settle(sv, base, token, Ok(checked)).map(|info| Some((info, out))),
        Err(e) => settle(sv, base, token, Err(e)).map(|info| Some((info, None))),
    }
}

/// The current session of the caller's token, **for the log only**: it checks the token on a read
/// connection and does nothing more. Unlike [`resolve_caller`], which [`settle`]s the check, it
/// writes nothing: not `last_seen_at`, not an agent token's use (`last_used_at`), not the end of an
/// idle session (an element the envelope rejected leaves no trace of the token). `None` for no
/// token, an invalid one or a session that is ending.
pub(super) fn peek_caller(
    app: &App,
    sv: &Services,
    caller: &Caller,
    presented: &Presented,
) -> Option<SessionInfo> {
    let token = caller.token.as_deref().filter(|t| !t.trim().is_empty())?;
    // Rejected by step 0: nobody, and no database is opened for the log.
    if presented.refusal().is_some() {
        return None;
    }
    let base = presented.base()?;
    let checked = sv.with_base_read(app, base, |conn| {
        check_token(app, sv, conn, presented, token, caller, false)
    });
    if let Ok(c) = checked
        && !matches!(c.write, Some(SessionWrite::End(_)))
    {
        return Some(c.info);
    }
    None
}

/// Checks `token`, read as `presented` ([`Presented::of`]), on `conn`, a connection of its
/// database, without writing. The check depends on the token kind through a `match` without `_`, so
/// a new token kind does not compile until it is checked here. A delegated token reaches step 1
/// (`crate::auth_delegated::resolve`) only as the [`crate::auth_delegated::Verified`] of step 0, so nothing gets past the
/// seal.
pub(crate) fn check_token(
    app: &App,
    sv: &Services,
    conn: &rusqlite::Connection,
    presented: &Presented,
    token: &str,
    caller: &Caller,
    activity: bool,
) -> Result<Checked, Error> {
    // Each check takes a ticket from the memory of live tokens before its first read
    // (`AuthService::check_hash`, `AuthService::check_agent`), so its result is remembered only if
    // no token has been ended since (`AuthService::note_live`).
    match presented {
        Presented::Absent | Presented::Invalid => Err(not_logged_in()),
        Presented::Login { base } => sv.auth.check(conn, base, token, activity),
        Presented::Stored { base, .. } => sv.auth.check_agent(conn, |conn| {
            crate::auth_agents::resolve(app, conn, base, token, caller)
        }),
        Presented::Delegated { verdict, .. } => {
            let verified = verdict.as_ref().as_ref().map_err(Clone::clone)?;
            sv.auth.check_agent(conn, |conn| {
                crate::auth_delegated::resolve(
                    app,
                    conn,
                    verified,
                    &sv.binding(),
                    &caller.peer,
                    &caller.agent,
                    sv.auth.idle_limit(),
                    sv.now(),
                )
            })
        }
    }
}

/// Performs the writes a token check leaves pending: an agent token's use and `last_seen_at` «if
/// free», and the end of a session through the queue (the result is then 1007). If the database is
/// gone, the error says why this process ended the session, if it did.
pub(crate) fn settle(
    sv: &Services,
    base: &str,
    token: &str,
    checked: Result<Checked, Error>,
) -> Result<SessionInfo, Error> {
    let checked = match checked {
        Ok(c) => c,
        // No such database: a session this process ended says why; a stored agent token is answered
        // like an unknown token of an existing database, so the code, the text and the data reveal
        // nothing about databases.
        Err(Error::NotFound { .. }) => {
            sv.auth.forget_live(token);
            return Err(match bearer(token) {
                Some(Bearer::Stored { .. }) => engine::users::invalid_agent_token(),
                Some(Bearer::Login { .. } | Bearer::Delegated { .. }) | None => sv
                    .auth
                    .ended_token_error(token)
                    .unwrap_or_else(not_logged_in),
            });
        }
        Err(e) => {
            sv.auth.forget_live(token);
            return Err(e);
        }
    };
    if !matches!(checked.write, Some(SessionWrite::End(_))) {
        sv.auth.note_live(token, &checked);
    }
    let info = checked.info;
    // An agent token is handled by its source: a stored one records its use as a service write,
    // merged and bounded in memory (rather than attempting a write on every channel call); a
    // delegated one writes nothing.
    match info.grant.as_ref().map(|g| &g.source) {
        Some(GrantSource::Stored { token_id, .. }) => {
            sv.service_write(
                base,
                crate::jobs::ServiceWrite::AgentTokenUsed {
                    token: token_id.clone(),
                },
            );
            return Ok(info);
        }
        Some(GrantSource::Delegated { .. }) => return Ok(info),
        None => {}
    }
    match checked.write {
        None => Ok(info),
        Some(SessionWrite::Seen) => {
            sv.service_write(
                base,
                crate::jobs::ServiceWrite::SessionSeen(Box::new(info.clone())),
            );
            Ok(info)
        }
        Some(SessionWrite::End(reason)) => {
            sv.auth.forget_live(token);
            let id = info.id.clone();
            // For idleness only if nobody renewed `last_seen_at` meanwhile (another process).
            let seen = (reason == "IDLE").then(|| info.last_seen_at.clone());
            // Through the writer of the sessions: the memory of the live tokens is cleared after
            // the commit of the end.
            let live = sv.auth.live_tokens().clone();
            sv.pool.write_soon(
                base,
                Box::new(move |conn| {
                    live.write(conn, |tx| tx.end_row(&id, reason, seen.as_deref()))
                        .map(|_| ())
                }),
            );
            Err(sv.auth.ending(&info, reason))
        }
    }
}

/// Checks the session of the caller's token and runs `f` with the session on the **same
/// connection** of its database (a read connection for a read-only message, otherwise the write
/// connection under the queue), so no restore, reset, end of session or user deactivation can
/// happen between the two. `Ok(None)` if there is no token. The check writes nothing on that
/// connection; `last_seen_at` is written «if free» after `f`. A session that is ending gives 1007:
/// its end is written through the queue and `f` does not run.
#[expect(
    clippy::expect_used,
    reason = "`with_base` runs its closure once, and `f` is called in it at most once"
)]
pub fn in_session<T>(
    app: &App,
    sv: &Services,
    caller: &Caller,
    presented: &Presented,
    activity: bool,
    f: impl FnOnce(&mut rusqlite::Connection, &SessionInfo) -> T,
) -> Result<Option<(SessionInfo, T)>, Error> {
    let Some(token) = caller.token.as_deref().filter(|t| !t.trim().is_empty()) else {
        return Ok(None);
    };
    if let Some(e) = presented.refusal() {
        return Err(e.clone());
    }
    let Some(base) = presented.base() else {
        return Err(not_logged_in());
    };
    let mut f = Some(f);
    let r = sv.with_base(app, base, |conn| {
        let checked = check_token(app, sv, conn, presented, token, caller, activity)?;
        if matches!(checked.write, Some(SessionWrite::End(_))) {
            return Ok((checked, None));
        }
        let out = (f.take().expect("runs once"))(conn, &checked.info);
        // What a read on this connection remembered (`engine::verdict`), written as a service write
        // «if free» after the lease is given back.
        let remembered = engine::verdict::take_remembered(conn);
        Ok((checked, Some((out, remembered))))
    });
    match r {
        Ok((checked, out)) => {
            let out = out.map(|(out, remembered)| {
                for v in remembered {
                    sv.service_write(base, crate::jobs::ServiceWrite::Verdict(Box::new(v)));
                }
                out
            });
            let info = settle(sv, base, token, Ok(checked))?;
            Ok(out.map(|out| (info, out)))
        }
        Err(e) => Err(settle(sv, base, token, Err(e))
            .err()
            .unwrap_or_else(not_logged_in)),
    }
}
