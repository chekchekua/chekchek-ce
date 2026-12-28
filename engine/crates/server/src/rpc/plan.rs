//! What a message needs before it runs: its database, its route (a read or a write connection), its
//! class and its queue.

use engine::usecase::{ReadClass, TrialClass};
use engine::{App, Error};
use rpc_kit::{Item, Message, Request, WireError};
use serde_json::json;

use crate::auth::SINGLE_BASE;
use crate::pool::Route;
use crate::services::Services;
use crate::usecases;

use super::token::{Presented, refuses_agent};
use super::trial::is_dry_run;

/// The maximum number of writing requests in one message. A batch is not a transaction, and each
/// element takes the writer on its own; a batch with more writes is rejected as a whole before any
/// request runs (1006 `BATCH_TOO_MANY_WRITES`).
pub const MAX_BATCH_WRITES: usize = 100;

/// The refusal of a message with more than [`MAX_BATCH_WRITES`] writing requests.
pub fn too_many_writes(writes: usize) -> Error {
    Error::refused(
        format!(
            "У пакеті {writes} запитів, що змінюють дані, а дозволено не більше {MAX_BATCH_WRITES}: розділіть пакет на кілька"
        ),
        json!({"kind": "BATCH_TOO_MANY_WRITES", "max": MAX_BATCH_WRITES, "writes": writes}),
    )
}

/// Whether an engine method runs on a read connection (`PRAGMA query_only`). The kind of its
/// handler decides (`EngineExt::runs_on_reader`): a read that writes nothing, not even inside its
/// dry run. A read that returns a file of personal data also runs there; it is recorded by a short
/// write after the lease (`Receipt::File`). `x-effect: NONE` on a writing handler is not enough:
/// such a method goes to the write connection like any other.
pub fn reads_only(method: Option<&engine::app::RpcMethod>) -> bool {
    method.is_some_and(|m| m.ext().runs_on_reader())
}

/// The route of one method: `(route, a method of the server)`.
pub fn route_of(
    app: &App,
    methods: usecases::Methods<'_>,
    method: &str,
    app_mode: bool,
) -> (Route, bool) {
    if let Some(m) = methods.find(app, method, app_mode) {
        let route = if m.ext().read_only {
            Route::Read
        } else {
            Route::Write
        };
        return (route, true);
    }
    if reads_only(app.rpc_method(method)) {
        (Route::Read, false)
    } else {
        // Every other method counts as writing, including one the engine does not know (which
        // answers -32601).
        (Route::Write, false)
    }
}

/// How a message reaches its database, decided before it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The token's database (without a token, the single database of `ledgerd serve --db`).
    pub base: Option<String>,
    /// Read when every call only reads; write when any call writes.
    pub route: Route,
    /// The message waits for its database before `spawn_blocking` and holds it, since every call is
    /// an engine call on the token's database. A message with a server method instead reaches
    /// databases one at a time on its thread (a use case may touch several, and holding one while
    /// waiting for another would impose an ordering on the queues of two databases).
    pub lease: bool,
    /// The number of writing requests in the message ([`MAX_BATCH_WRITES`]).
    pub writes: usize,
    /// Which turn queue a message without a lease, running on its own thread, waits in
    /// ([`queue_of`]).
    pub queue: usecases::Queue,
    /// [`ReadClass::SlowOnLargeData`] when the method class of any call in the message marks it as
    /// a computation ([`engine::usecase::Query::Speed`]): the read lease then takes one of the
    /// database's `readers − 1` computation permits.
    pub class: ReadClass,
    /// The message is one trial run ([`trial_of`]) and its class: the dispatcher repeats it
    /// behind the writers it gave way to (`engine::platform::trial`).
    pub trial: Option<TrialClass>,
}

impl Plan {
    /// The message's turn for a write lease in its database's queue (`crate::pool`): a message with
    /// a single trial run waits at the rank of its class, so only a lower-ranked trial in progress
    /// gives way to it.
    pub fn turn(&self) -> crate::pool::Turn {
        match self.trial {
            Some(class) => crate::pool::Turn::Trial(engine::platform::writers::Rank::of(class)),
            None => crate::pool::Turn::Write,
        }
    }
}

/// The trial run class of one request (`engine::platform::trial`): a [`engine::usecase::Trial`]
/// takes its declared class (`x-holdsWriter`), and a dry run of an engine method (`dryRun: true`)
/// is interactive. `None` if the request is not a trial run.
pub fn trial_of(app: &App, request: &Request) -> Option<TrialClass> {
    let method = app.rpc_method(request.method())?;
    match method.ext().trial {
        Some(class) => Some(class),
        None => is_dry_run(request.params()).then_some(TrialClass::Interactive),
    }
}

/// A message's queue ([`Plan::queue`]): the help queue ([`usecases::Queue::Help`]) when **any** of
/// its calls is a help method, otherwise the server queue. So a batch of a search and a server call
/// waits with help, and a search that builds the index never holds a login turn.
pub fn queue_of(
    app: &App,
    registry: usecases::Methods<'_>,
    methods: &[&str],
    app_mode: bool,
) -> usecases::Queue {
    let help = methods.iter().any(|method| {
        registry
            .find(app, method, app_mode)
            .is_some_and(|m| m.ext().queue == usecases::Queue::Help)
    });
    if help {
        usecases::Queue::Help
    } else {
        usecases::Queue::Server
    }
}

/// The methods of the requests in `msg` that the envelope accepted, in order (for the list of
/// running requests, `crate::running`).
pub fn methods_of(msg: Result<&Message, &WireError>) -> Vec<String> {
    // A message that is not JSON has no requests: iterating an error yields nothing.
    msg.into_iter()
        .flat_map(Message::items)
        .filter_map(|item| match item {
            Item::Request(r) => Some(r.method().to_string()),
            Item::Invalid(_) => None,
        })
        .collect()
}

/// The [`Plan`] of a message with the token `presented`. Only the requests the envelope accepted
/// count as calls; what it rejects is answered without a database. A call that an agent token is
/// not allowed to make ([`refuses_agent`]) counts as a read: a message whose every writing call is
/// rejected for its agent takes a read connection and never waits in the write queue, and the
/// rejections come there in the usual order (the user, then the token).
pub fn plan(
    app: &App,
    sv: &Services,
    msg: Result<&Message, &WireError>,
    presented: &Presented,
) -> Plan {
    let app_mode = sv.is_app_mode();
    let items: &[Item] = match msg {
        Ok(m) => m.items(),
        Err(_) => &[],
    };
    let mut route = Route::Read;
    let mut class = ReadClass::Fast;
    let mut engine_only = true;
    let mut calls = 0;
    let mut writes = 0;
    let agent = presented.agent();
    // Only the requests the envelope let through are calls.
    let requests: Vec<&Request> = items
        .iter()
        .filter_map(|item| match item {
            Item::Request(request) => Some(request),
            Item::Invalid(_) => None,
        })
        .collect();
    let methods: Vec<&str> = requests.iter().map(|r| r.method()).collect();
    for request in &requests {
        calls += 1;
        let method = request.method();
        let (r, server) = route_of(app, usecases::Methods::of(sv), method, app_mode);
        // A server call reaches its databases itself; a build artifact reaches none.
        engine_only &= !server && !conn_free(app, method);
        let refused = agent.is_some_and(|level| {
            refuses_agent(
                app,
                usecases::Methods::of(sv),
                method,
                request.params(),
                level,
                app_mode,
            )
        });
        let r = if refused { Route::Read } else { r };
        writes += usize::from(r == Route::Write);
        route = route.and(r);
        if app.rpc_method(method).is_some_and(|m| {
            m.ext().class_of_call(app, request.params()) == ReadClass::SlowOnLargeData
        }) {
            class = ReadClass::SlowOnLargeData;
        }
    }
    // A single call that is a trial run keeps nothing, so it can be run again.
    let trial = match requests.as_slice() {
        [request] if writes == 1 => trial_of(app, request),
        _ => None,
    };
    let base = match presented {
        Presented::Absent => (!app_mode).then(|| SINGLE_BASE.to_string()),
        Presented::Invalid
        | Presented::Login { .. }
        | Presented::Stored { .. }
        | Presented::Delegated { .. } => presented.base().map(str::to_string),
    };
    Plan {
        // A batch is not a transaction: a writing batch runs its elements one after another, each
        // with its own lease for its route, so it never holds the writer across all of them. A
        // read-only batch holds one read connection for all of them, as a single call does (not one
        // connection per request).
        lease: engine_only && base.is_some() && calls > 0 && (calls == 1 || writes == 0),
        writes,
        base,
        route,
        queue: queue_of(app, usecases::Methods::of(sv), &methods, app_mode),
        class,
        trial,
    }
}

/// The route of a message without a live session: no token, or a token its database reports as
/// giving none (one from another database with this database's id put in front, a made-up one or an
/// ended one; [`super::standing::standing`]). A call that needs a session is rejected with 1007 by its check before
/// it runs, so it counts as a read and never waits in the write queue just to be rejected. Only a
/// method that runs without a session ([`is_public`]: the login screen, the API description) keeps
/// its own route.
pub fn route_without_session(app: &App, sv: &Services, msg: Result<&Message, &WireError>) -> Route {
    let Ok(message) = msg else {
        return Route::Read;
    };
    let app_mode = sv.is_app_mode();
    message
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Request(r) if is_public(app, usecases::Methods::of(sv), r.method()) => {
                Some(route_of(app, usecases::Methods::of(sv), r.method(), app_mode).0)
            }
            Item::Request(_) | Item::Invalid(_) => None,
        })
        .fold(Route::Read, Route::and)
}

/// A method of the engine that is answered without a database and without a connection: an artifact
/// of the build (`engine::artifacts::Level::Build`) open to any caller (`Access::Anonymous`) or to
/// any logged-in user (`Access::Public`).
pub fn conn_free(app: &App, method: &str) -> bool {
    app.artifact_level(method) == Some(engine::artifacts::Level::Build)
        && app.rpc_method(method).is_some_and(|m| {
            let access = &m.ext().access;
            access.is_anonymous() || *access == engine::usecase::Access::Public
        })
}

/// Whether a method of the engine needs no login: its `ACCESS` is `Anonymous` (the metadata of the
/// modules and the description of the API: `meta.*`, `api.*`, `rpc.discover`, `system.info.get`).
/// Without a token these methods run on an in-memory database in the app mode, because they need no
/// database of their own.
pub(super) fn is_metadata(app: &App, method: &str) -> bool {
    app.rpc_method(method)
        .is_some_and(|m| m.ext().access.is_anonymous())
}

/// Whether a method is available without a login session, as its access says: a server method that
/// needs no session ([`usecases::ServerAccess::needs_session`]) or an engine method with
/// `Access::Anonymous` (there is no list of names).
pub fn is_public(app: &App, methods: usecases::Methods<'_>, method: &str) -> bool {
    match methods.get(method) {
        Some(m) => !m.ext().access.needs_session(),
        None => is_metadata(app, method),
    }
}
