//! Messages without a live session where the login is required: how the server tells them before a
//! database, how large they may be and which queue they wait in.

use engine::{App, Error, RpcOutput};
use rpc_kit::{Item, Message, WireError};
use serde_json::json;

use crate::auth::{AuthMode, Caller, SessionWrite, bearer};
use crate::pool::Route;
use crate::services::Services;
use crate::usecases;

use super::plan::{is_public, route_of};
use super::session::check_token;
use super::token::Presented;

/// The maximum number of elements in a message without a live session where login is required
/// («Транспорт»): a longer one gets a single −32600 `BATCH_TOO_LARGE_WITHOUT_SESSION`
/// ([`bound_without_session`]), and none of it runs. Without a login, no legitimate caller sends a
/// batch: the client sends batches only within a session (the dashboard, the API description, a
/// statement import), tools and channels send one request at a time, and the login screen calls one
/// method at a time. Four is enough for that screen (`auth.status.get`, `auth.user.list`,
/// `infobase.list`, `system.info.get`) should it ever send them as one batch, and it limits the
/// cost of a message without a login: one call of the API description is ≈ 2.9 MB of response and ≈
/// 22 MB of memory, so a batch of thousands of them took gigabytes.
pub const MAX_BATCH_WITHOUT_SESSION: usize = 4;

/// The `data.kind` of a rejection by [`MAX_BATCH_WITHOUT_SESSION`].
const BATCH_WITHOUT_SESSION: &str = "BATCH_TOO_LARGE_WITHOUT_SESSION";

/// Whether the limit and queues for messages without a live session apply to a message, as far as
/// can be known before the database is read ([`standing`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Neither applies, because login is optional (`serve --auth optional`: a call without a token
    /// is «Система», and a token that names no session could simply be omitted); or because the
    /// message has a token, is within the limit and has no method that runs without a session or
    /// writes (each request then checks the session itself on a read connection and is rejected
    /// with 1007 without one, so nothing runs); or because its token gave a live session on this
    /// database in this process a moment ago (`AuthService::seen_live`).
    Free,
    /// No live session where the login is required.
    WithoutSession,
    /// A token whose session only the database can tell ([`live_session`]): the message is longer
    /// than the limit, calls a method that runs without a session ([`is_public`]), or would enter
    /// its database's write queue (a token without a session there is rejected without waiting in
    /// it).
    Unknown,
}

/// The [`Standing`] of a message from `caller`, found without reading a database. A live session is
/// either a user's session that has not ended and is not ending with this request, or a valid agent
/// token (an agent is authenticated and sends batches legitimately). No token, a blank one, one
/// without a database or naming a missing database, a wrong secret, an ended or ending session and
/// a revoked or expired agent token give no live session.
pub fn standing(
    app: &App,
    sv: &Services,
    msg: Result<&Message, &WireError>,
    caller: &Caller,
) -> Standing {
    let token = match token_of(sv, caller) {
        Ok(token) => token,
        Err(standing) => return standing,
    };
    let Ok(message) = msg else {
        // An unreadable message runs nothing: it is answered as it is.
        return Standing::Free;
    };
    let public = message.items().iter().any(|item| match item {
        Item::Request(r) => is_public(app, usecases::Methods::of(sv), r.method()),
        Item::Invalid(_) => false,
    });
    let long = message.items().len() > MAX_BATCH_WITHOUT_SESSION;
    // A message that would enter the write queue of its token's database: a token that gives no
    // session there (one from another database with this database's id put in front, a made-up one
    // or an ended one) must not wait in that queue just to be rejected, so its session is
    // determined first unless it was seen live on this database a moment ago.
    let app_mode = sv.is_app_mode();
    let writes = message.items().iter().any(|item| match item {
        Item::Request(r) => {
            route_of(app, usecases::Methods::of(sv), r.method(), app_mode).0 == Route::Write
        }
        Item::Invalid(_) => false,
    });
    // A message within the limit, with nothing that runs without a session and nothing that writes,
    // has nothing to check first. A token seen live just now also skips the check, but never for a
    // message over the limit with a method that runs without a session: such a message could run
    // long without a session if the token had been invalidated elsewhere in the meantime. The only
    // legitimate batch of that kind is «Модель даних» of the API description, once per page.
    if (!long && !public && !writes) || (!(long && public) && sv.auth.seen_live(token)) {
        Standing::Free
    } else {
        Standing::Unknown
    }
}

/// The `caller` token that may name a live session where login is required. Otherwise `Err` with
/// the [`Standing`]: `Free` where login is optional, `WithoutSession` for a missing or blank token
/// or one that names no database. Messages ([`standing`]) and bodies ([`sender`]) share this rule.
fn token_of<'c>(sv: &Services, caller: &'c Caller) -> Result<&'c str, Standing> {
    if sv.auth.mode() != AuthMode::Required {
        return Err(Standing::Free);
    }
    let Some(token) = caller.token.as_deref().filter(|t| !t.trim().is_empty()) else {
        return Err(Standing::WithoutSession);
    };
    // A token that matches none of this server's formats names no database.
    if bearer(token).is_none() {
        return Err(Standing::WithoutSession);
    }
    Ok(token)
}

/// The [`Standing`] of a body's sender, from its headers alone (`crate::body`), like [`standing`]
/// but without the message: a token this process saw live a moment ago is `Free`, any other token
/// `Unknown` (its database decides, [`live_session`]).
pub fn sender(sv: &Services, caller: &Caller) -> Standing {
    match token_of(sv, caller) {
        Ok(token) if sv.auth.seen_live(token) => Standing::Free,
        Ok(_) => Standing::Unknown,
        Err(standing) => standing,
    }
}

/// Whether the `caller` token gives a live session ([`standing`]), checked on a read connection of
/// its database. Like [`super::session::peek_caller`], it writes nothing: not the use of an agent token, not
/// `last_seen_at`, not the end of an idle session. Returns `Err` if the database cannot tell right
/// now (1009: busy or being upgraded); the message is then rejected with that error, as its queue
/// would reject it.
pub fn live_session(app: &App, sv: &Services, caller: &Caller) -> Result<bool, Error> {
    let Some(token) = caller.token.as_deref().filter(|t| !t.trim().is_empty()) else {
        return Ok(false);
    };
    let presented = Presented::of(sv, caller);
    // A delegated token that step 0 rejects names no session, and its database is never opened for
    // it, including on the large-body path, which asks before the message is parsed.
    if presented.refusal().is_some() {
        return Ok(false);
    }
    let Some(base) = presented.base() else {
        return Ok(false);
    };
    let checked = sv.with_base_read(app, base, |conn| {
        check_token(app, sv, conn, &presented, token, caller, false)
    });
    match checked {
        Ok(c) if !matches!(c.write, Some(SessionWrite::End(_))) => {
            sv.auth.note_live(token, &c);
            Ok(true)
        }
        Ok(_) => {
            sv.auth.forget_live(token);
            Ok(false)
        }
        Err(e @ Error::Busy { .. }) => Err(e),
        // No database with that id, or no such session or agent token: nobody.
        Err(e) => {
            tracing::debug!(code = e.code(), "токен не дає сеансу");
            sv.auth.forget_live(token);
            Ok(false)
        }
    }
}

/// The rejection of a message without a live session that is longer than
/// [`MAX_BATCH_WITHOUT_SESSION`]: a single −32600 with `id: null` and the limit in `data`
/// (`{kind: "BATCH_TOO_LARGE_WITHOUT_SESSION", maxItems}`), like the limit on every batch. The
/// bytes are the same for any token (none, invalid, or an ended session), so it reveals nothing
/// about a token. `None` if within the limit.
pub fn bound_without_session(message: &Message) -> Option<RpcOutput> {
    if message.items().len() <= MAX_BATCH_WITHOUT_SESSION {
        return None;
    }
    // −32600 with the server's own `data`: the kit adds `data` to this error only for its own
    // limit, and the policy about the caller belongs to the server
    let error = json!({
        "code": WireError::invalid_request().code(),
        "message": format!(
            "Пакет без входу завеликий: щонайбільше {MAX_BATCH_WITHOUT_SESSION} запити в одному повідомленні. Увійдіть у базу, щоб надіслати довший пакет"
        ),
        "data": {"kind": BATCH_WITHOUT_SESSION, "maxItems": MAX_BATCH_WITHOUT_SESSION},
    });
    Some(RpcOutput {
        response: Some(json!({"jsonrpc": "2.0", "error": error, "id": null})),
        changes: Vec::new(),
    })
}

/// The queue of a message without a live session (`crate::AppState::dispatch_logged`). It is the
/// login queue when the message has no token and every request calls a login screen method
/// ([`super::features::LOGIN_SCREEN`]): that work is short, and users must be able to log in while the server is
/// flooded (the client forgets the token of an ended session, so users log in without one).
/// Everything else goes to the rest queue: the API description and metadata (`meta.*`, `api.*`,
/// `rpc.discover`, `system.info.get`; one `rpc.discover` call takes ≈ 22 MB of memory), server
/// administrator actions authenticated by password, a problem report (its delivery holds the turn)
/// and every message with a token that gave no session. Each request of such a message reads the
/// token's database again, so these messages share the few turns of this queue, not the many of the
/// login queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueWithoutSession {
    Login,
    Rest,
}

/// The [`QueueWithoutSession`] of a message.
pub fn queue_without_session(
    app: &App,
    sv: &Services,
    msg: Result<&Message, &WireError>,
    caller: &Caller,
) -> QueueWithoutSession {
    let app_mode = sv.is_app_mode();
    if caller
        .token
        .as_deref()
        .is_some_and(|t| !t.trim().is_empty())
    {
        return QueueWithoutSession::Rest;
    }
    let Ok(message) = msg else {
        return QueueWithoutSession::Rest;
    };
    let login = message.items().iter().all(|item| match item {
        Item::Request(r) => usecases::Methods::of(sv)
            .find(app, r.method(), app_mode)
            .is_some_and(|m| m.ext().login_screen),
        Item::Invalid(_) => false,
    });
    if login {
        QueueWithoutSession::Login
    } else {
        QueueWithoutSession::Rest
    }
}
