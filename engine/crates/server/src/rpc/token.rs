//! The token of a message as the dispatcher reads it before any database.

use engine::users::{AgentGrant, GrantSource, TokenAccess};
use engine::{App, Error};
use rpc_kit::{Item, Message, WireError};
use serde_json::{Map, Value};

use crate::auth::{Bearer, Caller, bearer};
use crate::auth_delegated::Verified;
use crate::pool::Route;
use crate::services::Services;
use crate::usecases;

use super::plan::route_of;
use super::trial::is_dry_run;

/// A message's token as the dispatcher reads it before any database: its kind, by the single token
/// grammar ([`bearer`]), and, for a delegated token, the verdict of step 0 (seal, fields, term;
/// `crate::auth_delegated::verify`, with no database and no queue). It is read once per message
/// ([`Presented::of`]) and carried by each request's dispatcher ([`super::Dispatch`]): every path to the
/// message's session checks the session from it, and a delegated token reaches its session check
/// only as a [`Verified`].
#[derive(Debug, Clone)]
pub enum Presented {
    /// No token (or a blank one).
    Absent,
    /// A token that matches none of this server's token formats: 1007 `NOT_LOGGED_IN` without
    /// opening a database, and the log shows no database for it.
    Invalid,
    /// A user's login session.
    Login { base: String },
    /// A stored agent token (`pri_core_agent_tokens`) and its level if the plan of a writing
    /// message has read it ([`with_stored_level`]); `None` if it has not been read.
    Stored {
        base: String,
        level: Option<TokenAccess>,
    },
    /// A delegated agent token and the verdict of step 0: its refusal is the refusal of the whole
    /// message, the public methods too.
    Delegated {
        base: String,
        verdict: Box<Result<Verified, Error>>,
    },
}

impl Presented {
    /// Reads the token of `caller` at the current time, with the keys and the binding secret of
    /// `sv`.
    pub fn of(sv: &Services, caller: &Caller) -> Presented {
        let Some(token) = caller.token.as_deref().filter(|t| !t.trim().is_empty()) else {
            return Presented::Absent;
        };
        let Some(b) = bearer(token) else {
            return Presented::Invalid;
        };
        let base = b.base().as_str().to_string();
        match b {
            Bearer::Login { .. } => Presented::Login { base },
            Bearer::Stored { .. } => Presented::Stored { base, level: None },
            Bearer::Delegated { .. } => Presented::Delegated {
                base,
                verdict: Box::new(crate::auth_delegated::verify(
                    token,
                    &sv.keys(),
                    &sv.binding(),
                    sv.now(),
                )),
            },
        }
    }

    /// The database the token names, as parsed from its format.
    pub fn base(&self) -> Option<&str> {
        match self {
            Presented::Absent | Presented::Invalid => None,
            Presented::Login { base }
            | Presented::Stored { base, .. }
            | Presented::Delegated { base, .. } => Some(base),
        }
    }

    /// The step 0 rejection of a delegated token, which is the response to every request in its
    /// message.
    pub fn refusal(&self) -> Option<&Error> {
        match self {
            Presented::Delegated { verdict, .. } => verdict.as_ref().as_ref().err(),
            Presented::Absent
            | Presented::Invalid
            | Presented::Login { .. }
            | Presented::Stored { .. } => None,
        }
    }

    /// A delegated token: a check of it that fails is answered, never a call without a session
    /// (an agent with an invalid token does not act anonymously).
    pub(super) fn is_delegated(&self) -> bool {
        matches!(self, Presented::Delegated { .. })
    }

    /// What the plan knows about an agent token: `None` if there is none; `Some(None)` for a stored
    /// token whose row has not been read; `Some(Some(level))` for a delegated token, or for a
    /// stored one whose level was read from its row before the plan ([`with_stored_level`]).
    pub(super) fn agent(&self) -> Option<Option<TokenAccess>> {
        match self {
            Presented::Stored { level, .. } => Some(*level),
            Presented::Delegated { verdict, .. } => match verdict.as_ref() {
                Ok(v) => Some(Some(v.access())),
                // saturate: a token refused by step 0 has its message refused before any plan
                Err(_) => None,
            },
            Presented::Absent | Presented::Invalid | Presented::Login { .. } => None,
        }
    }
}

/// Decides, before touching any database, whether the dispatcher rejects an agent token's call
/// regardless of what the database says. It rejects a method found in neither the engine's registry
/// nor the server's (the engine rejects every such agent call: `App::call_as`),
/// `AgentPolicy::Never`, `x-effect` `ADMIN` / `EXTERNAL`, an unknown param and, for a known level
/// (`Some`: a delegated token, or a stored one whose row the plan has read, [`with_stored_level`]),
/// the level `READ` on a method that writes. The exception is a dry run (`dryRun: true`,
/// [`is_dry_run`]) of a method on the closed list (`x-dryRun: READ`): the plan treats it as a
/// write, and it waits in the write queue like any dry run. This function uses the same checks the
/// dispatcher answers with (`engine::platform::api::access::authorize`, `check_params`), so a
/// rejected call goes to a read connection and never waits in the write queue.
pub fn refuses_agent(
    app: &App,
    methods: usecases::Methods<'_>,
    method: &str,
    params: &Value,
    level: Option<TokenAccess>,
    app_mode: bool,
) -> bool {
    use engine::platform::api::access::{MethodAccess, authorize, check_params};
    let grant = AgentGrant {
        // saturate: a level not read before opening the database (a stored token of a message that
        // only reads, or a database that could not tell, `with_stored_level`) rejects nothing by
        // level; the token's row decides inside
        access: level.unwrap_or(TokenAccess::Write),
        source: GrantSource::Stored {
            token_id: String::new(),
            // Whether the token is of a service changes nothing in this check.
            service: None,
        },
    };
    let empty = Value::Object(Map::new());
    let params = if params.is_null() { &empty } else { params };
    if let Some(m) = methods.find(app, method, app_mode) {
        let access = MethodAccess {
            name: m.name(),
            effect: m.ext().effect,
            agent: m.ext().agent,
            read_dry_run: false,
        };
        // A method of the server is never a dry run (`dryRun` is a plan of the engine).
        return authorize(&grant, access, false).is_err()
            || check_params(m.info(), params).is_err();
    }
    let Some((effect, agent)) = engine::platform::api::access::engine_method(app, method) else {
        return true;
    };
    let access = MethodAccess {
        name: method,
        effect,
        agent,
        read_dry_run: app
            .rpc_method(method)
            .is_some_and(|m| m.ext().read_token_dry_run()),
    };
    authorize(&grant, access, is_dry_run(params)).is_err()
        || app
            .rpc_method(method)
            .is_some_and(|m| check_params(m.info(), params).is_err())
}

/// Whether planning `msg` needs the level of its stored agent token. It does if the token's row has
/// not been read and some request would write unless the level rejects it: a writing method that
/// the token is not rejected for regardless of its level. A message that only reads, or whose
/// writes are rejected anyway, reads no row before it is planned.
pub fn needs_stored_level(
    app: &App,
    sv: &Services,
    msg: Result<&Message, &WireError>,
    presented: &Presented,
) -> bool {
    if !matches!(presented, Presented::Stored { level: None, .. }) {
        return false;
    }
    let Ok(message) = msg else {
        return false;
    };
    let app_mode = sv.is_app_mode();
    message.items().iter().any(|item| match item {
        Item::Request(r) => {
            route_of(app, usecases::Methods::of(sv), r.method(), app_mode).0 != Route::Read
                && !refuses_agent(
                    app,
                    usecases::Methods::of(sv),
                    r.method(),
                    r.params(),
                    None,
                    app_mode,
                )
        }
        Item::Invalid(_) => false,
    })
}

/// Returns `presented` with the level of its stored agent token for the plan. The level comes from
/// the memory of live tokens if a call with this token checked its row a moment ago, and otherwise
/// from one read of the row on a read connection of its database ([`crate::auth_agents::level`]). A
/// token that gives no session is planned as `READ`: every call of it is rejected with 1007 on a
/// read connection, and none waits in the write queue. This covers no such row, a wrong secret, a
/// revoked token, a disabled user **and a missing database**, all answered and handled like an
/// unknown token, so the plan reveals nothing about databases. If the database cannot tell right
/// now (busy or being upgraded), the level stays unread: the plan takes the strict side, a write,
/// and the call is answered in its turn.
pub fn with_stored_level(
    app: &App,
    sv: &Services,
    caller: &Caller,
    presented: Presented,
) -> Presented {
    let (Presented::Stored { base, level: None }, Some(token)) =
        (&presented, caller.token.as_deref())
    else {
        return presented;
    };
    if let Some(level) = sv.auth.live_verdict(token).and_then(|v| v.agent) {
        return Presented::Stored {
            base: base.clone(),
            level: Some(level),
        };
    }
    let level = match sv.with_base_read(app, base, |conn| {
        crate::auth_agents::level(app, conn, token)
    }) {
        Ok(Some(level)) => level,
        // Nobody (no row or no database): a token that gives no session writes nothing.
        Ok(None) | Err(Error::NotFound { .. }) => TokenAccess::Read,
        Err(e) => {
            tracing::debug!(
                code = e.code(),
                "рівень токена агента до плану не прочитано"
            );
            return presented;
        }
    };
    Presented::Stored {
        base: base.clone(),
        level: Some(level),
    }
}
