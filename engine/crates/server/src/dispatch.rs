//! The path of one message from the transport to the dispatcher ([`crate::rpc`]): the parse, the
//! token, the session, the turns, the plan and the lease of its database, then the call on a
//! blocking thread and the work after the lease. Every wait comes before the thread, so a waiting
//! message takes none.

use std::sync::Arc;
use std::time::{Duration, Instant};

use engine::RpcOutput;
use engine::error::BusyKind;
use engine::usecase::{ReadClass, TrialClass};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::artifacts::{BakedAnswer, Splice};
use crate::auth::Caller;
use crate::body::Read;
use crate::jobs::JobKind;
use crate::logging::{self, CallMeta, RequestLog};
use crate::pool::{self, Lease, LeaseClock, Route};
use crate::rpc::{self, Handled, Parsed, Presented};
use crate::upgrade::Upgrades;
use crate::{ANONYMOUS_WAIT, AppState, PARSE_INLINE_BYTES, dry_runs, usecases};

/// What a message gave: the response, who made each request (`logging::CallMeta`) and the artifacts
/// left in the response as placeholders (`crate::artifacts`).
pub(crate) type Answered = (RpcOutput, Vec<CallMeta>, Vec<BakedAnswer>);

/// A message as the dispatcher received it.
struct Incoming {
    parsed: Parsed,
    /// The size of its body, for the bound of a read-only token's dry run.
    bytes: usize,
    caller: Caller,
}

impl AppState {
    /// Handles a JSON-RPC message of this computer without a token.
    pub async fn dispatch(&self, text: String) -> RpcOutput {
        self.dispatch_as(text, Caller::local()).await
    }

    /// Handles a JSON-RPC message from `caller` on the current thread, like
    /// [`AppState::dispatch_as`] but without waiting for the database. For tools and tests outside
    /// an async runtime (the server-level API examples, `golden_tests::server_examples`).
    pub fn dispatch_blocking(&self, text: &str, caller: &Caller) -> RpcOutput {
        // A started long write: its steps on the queue, the answer of its method at its end.
        self.live().dispatch_blocking(text, caller)
    }

    /// Handles a JSON-RPC message from `caller` on a blocking thread. No server lock is taken here.
    /// Other clients learn what the calls changed through the database's change feed
    /// (`changes.since`), which the engine dispatcher writes in the call's transaction. A message
    /// of engine calls first waits for its database (a read connection, or its turn in the write
    /// queue) **before** its thread: a waiting call takes no thread, and after
    /// [`pool::PoolLimits::write_wait`] it is rejected with 1009 `BUSY` without running. A message
    /// with a server method waits for its turn among [`crate::SERVER_JOBS`] the same way.
    pub async fn dispatch_as(&self, text: String, caller: Caller) -> RpcOutput {
        self.dispatch_logged(text, caller).await.0
    }

    /// [`AppState::dispatch_as`] with who made each request of the message and what it changed
    /// (`logging::CallMeta`, one per request; none for a message refused before it ran): what
    /// the log of requests shows (`logging::RequestLog::finish`).
    pub async fn dispatch_logged(
        &self,
        text: String,
        caller: Caller,
    ) -> (RpcOutput, Vec<CallMeta>) {
        self.dispatch_with_log(text, caller, None).await
    }

    /// [`AppState::dispatch_logged`] that also gives `log` the message as the envelope parsed it
    /// (`logging::RequestLog::read`): the log of requests never reads the body itself.
    ///
    /// A message without a live session where the login is required is refused past
    /// [`crate::MAX_BATCH_WITHOUT_SESSION`] before anything else. Otherwise it waits for a turn in a
    /// separate queue, [`crate::ANONYMOUS_JOBS`] or [`crate::LOGIN_JOBS`], before the queue of its
    /// database and instead of [`crate::SERVER_JOBS`] and [`crate::HELP_JOBS`]. `rpc::standing`
    /// decides this: the session of a token is read on a blocking thread only for a message longer
    /// than the bound, with an API description or metadata method, or bound for the write queue. A
    /// token seen live a moment ago spares that read, except for a message that is both longer than
    /// the bound and has such a method.
    pub async fn dispatch_with_log(
        &self,
        text: String,
        caller: Caller,
        log: Option<&mut RequestLog>,
    ) -> (RpcOutput, Vec<CallMeta>) {
        let (out, calls, _) = self
            .dispatch_read(Read::text(text), caller, log, Splice::Inline)
            .await;
        (out, calls)
    }

    /// [`AppState::dispatch_with_log`] for a body the server read itself (`crate::body`): what the
    /// read learned about the session is not checked again, and a big body without a session keeps
    /// its turn through parsing and the call.
    pub(crate) async fn dispatch_read(
        &self,
        read: Read,
        caller: Caller,
        mut log: Option<&mut RequestLog>,
        splice: Splice,
    ) -> Answered {
        let Read { text, live, turn } = read;
        let bytes = text.len();
        let (parsed, body_turn) = parse(text, turn).await;
        if let Some(log) = &mut log {
            log.read(parsed.as_ref());
        }
        let message = Incoming {
            parsed,
            bytes,
            caller,
        };

        match self.run(message, live, body_turn, log, splice).await {
            Ok(answered) => answered,
            Err(refusal) => (refusal, Vec::new(), Vec::new()),
        }
    }

    /// Runs `message` once it has its session, its turns and its database. `Err` is the response to
    /// a message that did not run. `live` is what reading the body learned about the session.
    async fn run(
        &self,
        message: Incoming,
        live: Option<bool>,
        body_turn: Option<OwnedSemaphorePermit>,
        mut log: Option<&mut RequestLog>,
        splice: Splice,
    ) -> Result<Answered, RpcOutput> {
        let presented = self.admitted(&message)?;
        let without_session = self.is_without_session(&message, live).await?;
        if without_session {
            refuse_past_the_bound(&message, &mut log)?;
        }
        // Before the database queue, so while it waits it holds neither a read connection nor a turn
        // used by logged-in users.
        let anonymous = if without_session {
            Some(self.anonymous_turn(&message).await?)
        } else {
            None
        };
        // A message without a live session takes no lease and gets 1007 for a dry run anyway:
        // neither its token's level nor the bounds of the dry runs matter to it.
        let (presented, dry_runs) = if without_session {
            (presented, None)
        } else {
            let presented = self.with_level(&message, presented).await;
            let ticket = self.dry_run_ticket(&message, &presented)?;
            (presented, ticket)
        };

        let plan = self.planned(&message, &presented, without_session).await?;
        let clock = LeaseClock::default();
        let lease = self.lease(&message, &plan, &clock, &mut log).await?;
        // A message without a lease reaches its databases on its own thread, so it takes a turn
        // first; a message without a session already has one.
        let server = if lease.is_none() && anonymous.is_none() {
            Some(self.server_turn(&message, plan.queue).await?)
        } else {
            None
        };

        // Counted as running until answered, for a bug report: the wait for the database was timed
        // by the clock above; the work starts now.
        let _running = self.services.running.enter(
            plan.base.clone(),
            rpc::methods_of(message.parsed.as_ref()),
            plan.route,
        );
        // The answer if the thread of the call fails: −32603 to each request with its id.
        let fallback = rpc::Fallback::of(&self.app, &self.services, message.parsed.as_ref());
        let job = Job {
            computation: Computation::of(&plan, &message.parsed, &clock),
            trial_again: TrialAgain::of(&plan, &message.parsed, &clock),
            route: plan.route,
            lease,
            dry_runs,
            turns: [body_turn, anonymous, server]
                .into_iter()
                .flatten()
                .collect(),
            parsed: message.parsed,
            call: Call {
                state: self.clone(),
                caller: message.caller,
                presented,
                splice,
            },
        };
        let handled = crate::blocking(move || job.run()).await;

        // A message without a lease has no times: its clock was never started.
        if let Some(log) = &mut log {
            log.lease(clock.times());
        }
        if let (Some(base), true) = (&plan.base, plan.lease) {
            self.services.pool.release_unopened(base);
        }
        let handled = handled.unwrap_or_else(|e| Handled {
            output: fallback.internal(&e.to_string()),
            ..Default::default()
        });
        Ok((handled.output, handled.calls, handled.baked))
    }

    /// The same error for every request of `message`.
    fn refused(&self, message: &Incoming, e: &engine::Error) -> RpcOutput {
        rpc::refused(&self.app, &self.services, message.parsed.as_ref(), e)
    }

    /// The token of `message`, checked before planning, queueing or leasing: if step 0 rejects a
    /// delegated token, that rejection answers the whole message at once, with no database,
    /// connection or turn.
    fn admitted(&self, message: &Incoming) -> Result<Presented, RpcOutput> {
        let presented = Presented::of(&self.services, &message.caller);
        if let Some(e) = presented.refusal()
            && let Ok(parsed) = message.parsed.as_ref()
        {
            tracing::info!(code = e.code(), "делегований токен відхилено до бази");
            return Err(rpc::refused_by_token(parsed, || self.refused(message, e)));
        }
        Ok(presented)
    }

    /// Whether `message` has no live session where the login is required.
    async fn is_without_session(
        &self,
        message: &Incoming,
        live: Option<bool>,
    ) -> Result<bool, RpcOutput> {
        let (parsed, caller) = (message.parsed.as_ref(), &message.caller);
        match rpc::standing(&self.app, &self.services, parsed, caller) {
            rpc::Standing::Free => Ok(false),
            rpc::Standing::WithoutSession => Ok(true),
            rpc::Standing::Unknown => match live {
                // Reading the body checked it a moment ago.
                Some(live) => Ok(!live),
                None => match self.check_session(caller).await {
                    Ok(live) => Ok(!live),
                    Err(e) => Err(self.refused(message, &e)),
                },
            },
        }
    }

    /// How long a message without a known session waits for its turn: [`ANONYMOUS_WAIT`]. While the
    /// server starts, it waits as long as a write: the warm-up bakes the artifacts of the build,
    /// the calls that need them hold their turns until it ends, and a short wait would answer the
    /// first clients «busy».
    pub(crate) fn anonymous_wait(&self) -> Duration {
        if self.services.jobs.busy_with(JobKind::Warmup, None) {
            self.services.pool.limits().write_wait
        } else {
            ANONYMOUS_WAIT
        }
    }

    /// Whether `caller`'s token gives a live session (`rpc::live_session`), checked on a blocking
    /// thread under a [`crate::SESSION_CHECK_JOBS`] turn, so a flood of made-up tokens takes few
    /// threads and few read connections of a database. `Err` is a 1009 rejection: no turn within
    /// [`AppState::anonymous_wait`], or the database cannot answer right now.
    pub(crate) async fn check_session(&self, caller: &Caller) -> Result<bool, engine::Error> {
        let Some(check) = turn(&self.session_checks, self.anonymous_wait()).await else {
            tracing::info!("сервер зайнятий: сеанс не перевірено, запит відхилено");
            return Err(engine::Error::busy(BusyKind::Busy));
        };
        let (s, c) = (self.clone(), caller.clone());
        let live = crate::blocking(move || {
            let _check = check;
            rpc::live_session(&s.app, &s.services, &c)
        })
        .await;
        // A check that failed tells no session.
        let live = match live {
            Ok(live) => live,
            Err(e) => {
                tracing::warn!("сеанс не перевірено: {e}");
                Ok(false)
            }
        };
        if let Err(e) = &live {
            tracing::info!(code = e.code(), "сеанс не перевірено: запит відхилено");
        }
        live
    }

    /// The separate turn of a message without a session: [`crate::LOGIN_JOBS`] for the login screen,
    /// [`crate::ANONYMOUS_JOBS`] for the rest.
    async fn anonymous_turn(&self, message: &Incoming) -> Result<OwnedSemaphorePermit, RpcOutput> {
        let queue = rpc::queue_without_session(
            &self.app,
            &self.services,
            message.parsed.as_ref(),
            &message.caller,
        );
        let (jobs, wait) = match queue {
            rpc::QueueWithoutSession::Rest => (&self.anonymous_jobs, self.anonymous_wait()),
            rpc::QueueWithoutSession::Login => {
                (&self.login_jobs, self.services.pool.limits().write_wait)
            }
        };
        turn(jobs, wait).await.ok_or_else(|| {
            tracing::info!("сервер зайнятий: запит без входу відхилено");
            self.refused(message, &engine::Error::busy(BusyKind::Busy))
        })
    }

    /// `presented` with the level of its stored agent token, for a message that writes.
    async fn with_level(&self, message: &Incoming, presented: Presented) -> Presented {
        let parsed = message.parsed.as_ref();
        if rpc::needs_stored_level(&self.app, &self.services, parsed, &presented) {
            self.stored_level(&message.caller, presented).await
        } else {
            presented
        }
    }

    /// Returns `presented` with the level of its stored agent token (`rpc::with_stored_level`). The
    /// token row is read on a read connection of its database, on a blocking thread under a
    /// [`crate::SESSION_CHECK_JOBS`] turn, like a session check ahead of the queue. If there is no
    /// turn within [`AppState::anonymous_wait`] or the thread fails, the level stays unread and the message is
    /// planned without it (a write that waits for its turn).
    async fn stored_level(&self, caller: &Caller, presented: Presented) -> Presented {
        let Some(check) = turn(&self.session_checks, self.anonymous_wait()).await else {
            tracing::info!("сервер зайнятий: рівень токена агента до плану не прочитано");
            return presented;
        };
        let (s, c, unread) = (self.clone(), caller.clone(), presented.clone());
        let read = crate::blocking(move || {
            let _check = check;
            rpc::with_stored_level(&s.app, &s.services, &c, presented)
        })
        .await;
        match read {
            Ok(presented) => presented,
            Err(e) => {
                tracing::warn!("рівень токена агента до плану не прочитано: {e}");
                unread
            }
        }
    }

    /// The bounds of a read-only token's dry runs: past one the message is answered before
    /// planning, without touching a database or the write queue. The ticket lives as long as the
    /// job: the key counts as running until the message ends, and the time it holds the write queue
    /// is counted from when it enters the queue.
    fn dry_run_ticket(
        &self,
        message: &Incoming,
        presented: &Presented,
    ) -> Result<Option<dry_runs::Ticket>, RpcOutput> {
        let parsed = message.parsed.as_ref();
        rpc::limit_dry_runs(
            &self.app,
            &self.services,
            parsed,
            presented,
            &message.caller,
            message.bytes,
        )
        .map_err(|e| rpc::refused_with(&self.app, &self.services, parsed, &e))
    }

    /// The plan of `message`. The token's verdict goes into it: a call the agent is denied is
    /// planned as a read. `Err` answers a message whose database is being upgraded, or that writes
    /// more than [`rpc::MAX_BATCH_WRITES`] times.
    async fn planned(
        &self,
        message: &Incoming,
        presented: &Presented,
        without_session: bool,
    ) -> Result<rpc::Plan, RpcOutput> {
        let parsed = message.parsed.as_ref();
        let mut plan = rpc::plan(&self.app, &self.services, parsed, presented);
        if without_session {
            // Only login screen methods write; the other calls, which will be rejected, are planned
            // as reads, so none waits in the write queue. No lease either: the calls reach the
            // database one at a time (the token check, a read), and an API description call never
            // takes a read connection away from that database's users.
            plan.route = rpc::route_without_session(&self.app, &self.services, parsed);
            plan.lease = false;
        }

        // A database still waiting for its startup migrations, or being upgraded
        // (`crate::upgrade`). A message without a session does not wait: it holds a turn few have.
        let patience = if without_session {
            Duration::ZERO
        } else {
            self.upgrade_patience
        };
        if let Some(base) = &plan.base
            && !self.services.upgrades.ready(base, patience).await
        {
            tracing::info!(base = %base, "базу оновлюють: запит відхилено");
            return Err(self.refused(message, &Upgrades::refusal()));
        }
        if plan.writes > rpc::MAX_BATCH_WRITES {
            return Err(self.refused(message, &rpc::too_many_writes(plan.writes)));
        }
        Ok(plan)
    }

    /// The lease of the database of `message`, if its plan takes one. `clock` measures the waits of
    /// the lease and its hold of the write connection for the log of requests, also of a lease
    /// refused past the limit (1009 `BUSY`).
    async fn lease(
        &self,
        message: &Incoming,
        plan: &rpc::Plan,
        clock: &LeaseClock,
        log: &mut Option<&mut RequestLog>,
    ) -> Result<Option<Lease>, RpcOutput> {
        let (Some(base), true) = (&plan.base, plan.lease) else {
            return Ok(None);
        };
        let lease = self
            .services
            .pool
            .lease_as(base, plan.route, plan.class, plan.turn(), clock.clone())
            .await;
        lease.map(Some).map_err(|e| {
            tracing::info!(base = %base, code = e.code(), "базу зайнято: запит відхилено");
            if let Some(log) = log {
                log.lease(clock.times());
            }
            self.refused(message, &e)
        })
    }

    /// The turn of a message that reaches its databases on its own thread.
    async fn server_turn(
        &self,
        message: &Incoming,
        queue: usecases::Queue,
    ) -> Result<OwnedSemaphorePermit, RpcOutput> {
        let jobs = match queue {
            usecases::Queue::Help => &self.help_jobs,
            usecases::Queue::Server => &self.server_jobs,
        };
        let wait = self.services.pool.limits().write_wait;
        turn(jobs, wait).await.ok_or_else(|| {
            tracing::info!("сервер зайнятий: запит відхилено");
            self.refused(message, &engine::Error::busy(BusyKind::Busy))
        })
    }
}

/// A turn among `jobs`, or `None` if there is none within `wait`.
async fn turn(jobs: &Arc<Semaphore>, wait: Duration) -> Option<OwnedSemaphorePermit> {
    match tokio::time::timeout(wait, jobs.clone().acquire_owned()).await {
        Ok(Ok(turn)) => Some(turn),
        // saturate: every caller answers «busy» to a message without a turn
        Ok(Err(_)) | Err(_) => None,
    }
}

/// Parses a body. A big one (bank statements) is parsed on a blocking thread; the turn of a big body
/// without a session goes with it, because parsing continues even if the client disconnects.
async fn parse(
    text: String,
    body_turn: Option<OwnedSemaphorePermit>,
) -> (Parsed, Option<OwnedSemaphorePermit>) {
    if text.len() <= PARSE_INLINE_BYTES {
        return (rpc::parse(&text), body_turn);
    }
    crate::blocking(move || (rpc::parse(&text), body_turn))
        .await
        // A failed thread of the parse is an internal failure, not a body that is not JSON.
        .unwrap_or_else(|e| (Err(rpc_kit::WireError::internal(&e.to_string())), None))
}

/// Refuses a message without a live session over its bound: one response, nothing runs, no queue.
fn refuse_past_the_bound(
    message: &Incoming,
    log: &mut Option<&mut RequestLog>,
) -> Result<(), RpcOutput> {
    let Ok(parsed) = message.parsed.as_ref() else {
        return Ok(());
    };
    let Some(refusal) = rpc::bound_without_session(parsed) else {
        return Ok(());
    };
    let items = parsed.items().len();
    // The request log writes its own line for it.
    if !logging::request_log_on() {
        tracing::info!(items, "пакет без входу завеликий: запит відхилено");
    }
    if let Some(log) = log {
        log.refused_whole(items);
    }
    Err(refusal)
}

/// Everything a message is called with, whichever time it runs.
struct Call {
    state: AppState,
    caller: Caller,
    presented: Presented,
    splice: Splice,
}

impl Call {
    fn handle(&self, parsed: Parsed) -> Handled {
        rpc::handle_parsed_with(
            &self.state.app,
            &self.state.services,
            parsed,
            &self.caller,
            &self.presented,
            self.splice,
        )
    }

    /// The error `e` as the answer of a run that got no lease.
    fn refused(&self, parsed: &Parsed, e: &engine::Error) -> Handled {
        Handled {
            output: rpc::refused(&self.state.app, &self.state.services, parsed.as_ref(), e),
            ..Default::default()
        }
    }

    /// Waits on this blocking thread for another lease of `base`.
    fn lease_again(
        &self,
        base: &str,
        route: Route,
        class: ReadClass,
        turn: pool::Turn,
        clock: LeaseClock,
    ) -> Result<Lease, engine::Error> {
        let pool = &self.state.services.pool;
        tokio::runtime::Handle::current().block_on(pool.lease_as(base, route, class, turn, clock))
    }
}

/// The work of a message on its blocking thread.
struct Job {
    call: Call,
    parsed: Parsed,
    route: Route,
    lease: Option<Lease>,
    dry_runs: Option<dry_runs::Ticket>,
    computation: Option<Computation>,
    trial_again: Option<TrialAgain>,
    /// Held to the end of the call, also when the caller stops waiting for it.
    turns: Vec<OwnedSemaphorePermit>,
}

impl Job {
    fn run(self) -> Handled {
        let Job {
            call,
            parsed,
            route,
            lease,
            mut dry_runs,
            computation,
            trial_again,
            turns: _turns,
        } = self;
        let ((mut h, computes), gave_way) = first_run(
            &call,
            parsed,
            lease,
            route,
            &mut dry_runs,
            computation.is_some(),
        );
        if computes && let Some(second) = computation {
            h = second.run(&call, route);
        }
        if gave_way && let Some(again) = trial_again {
            h = again.run(&call, route, h);
        }
        // The key's trial-run time in the write queue ends when its leases are released.
        drop(dry_runs);

        let state = &call.state;
        // The answers of documents after the lease, on a read connection: the write connection
        // serves the next writer meanwhile.
        h.complete_answers(&state.app, &state.services);
        // Run the steps of a started long write on the queue, after the lease is released.
        h.complete_jobs(&state.app, &state.job_server());
        // A use case's network work (delivering a bug report) runs after the call, without the
        // database.
        h.run_deferred();
        if h.shutdown {
            state.shutdown.notify_one();
        }
        h
    }
}

/// The first run of a message, under `lease`: its answer, whether it must run again as a
/// computation (only with `may_compute`), and whether it was a trial that gave way to a writer.
fn first_run(
    call: &Call,
    parsed: Parsed,
    lease: Option<Lease>,
    route: Route,
    dry_runs: &mut Option<dry_runs::Ticket>,
    may_compute: bool,
) -> ((Handled, bool), bool) {
    use engine::platform::trial::{giving_way, last_attempt, last_limit};
    // The lease holds the place of the last attempt (`pool::Slot::admit`): its trial runs as the
    // last attempt.
    let last = lease.as_ref().is_some_and(Lease::holds_place);
    let _held = pool::enter(lease, route);
    if let Some(ticket) = dry_runs {
        ticket.hold();
    }
    giving_way(|| {
        if may_compute {
            engine::verdict::escalation::interactive(|| call.handle(parsed))
        } else if last {
            (last_attempt(last_limit(), || call.handle(parsed)), false)
        } else {
            (call.handle(parsed), false)
        }
    })
}

/// The second phase of a fast read. If the first would have to compute a remembered verdict (an
/// input changed), it returns the interactive read connection and the message runs again under a
/// computation lease (one of the database's `readers − 1`), since a fast lease never computes a
/// verdict (`engine::verdict::escalation`; the `FAST_OR_COMPUTES` queries and the light signals).
struct Computation {
    base: String,
    parsed: Parsed,
    clock: LeaseClock,
}

impl Computation {
    /// The second phase of a message planned as `plan`; `None` for one that has none.
    fn of(plan: &rpc::Plan, parsed: &Parsed, clock: &LeaseClock) -> Option<Computation> {
        let base = plan.base.as_ref().filter(|_| plan.lease)?;
        let fast = plan.class == ReadClass::Fast && plan.route == Route::Read;
        fast.then(|| Computation {
            base: base.clone(),
            parsed: parsed.clone(),
            clock: clock.clone(),
        })
    }

    fn run(self, call: &Call, route: Route) -> Handled {
        let class = ReadClass::SlowOnLargeData;
        match call.lease_again(&self.base, route, class, pool::Turn::Write, self.clock) {
            Ok(lease) => {
                let _held = pool::enter(Some(lease), route);
                // The queries `FAST_OR_COMPUTES` start at their computation.
                engine::verdict::escalation::second(|| call.handle(self.parsed))
            }
            Err(e) => call.refused(&self.parsed, &e),
        }
    }
}

/// A message of one trial run that gave way to a writer (`engine::platform::trial`). It runs again
/// (nothing of it was kept), each time behind the writers it gave way to, because the queue for a
/// database's write permit is FIFO.
struct TrialAgain {
    base: String,
    parsed: Parsed,
    clock: LeaseClock,
    class: TrialClass,
}

impl TrialAgain {
    /// The repeats of a message planned as `plan`; `None` for one that is not a single trial run.
    fn of(plan: &rpc::Plan, parsed: &Parsed, clock: &LeaseClock) -> Option<TrialAgain> {
        let base = plan.base.as_ref().filter(|_| plan.lease)?;
        Some(TrialAgain {
            base: base.clone(),
            parsed: parsed.clone(),
            clock: clock.clone(),
            class: plan.trial?,
        })
    }

    /// Runs the message again while it gives way, up to
    /// [`engine::platform::trial::GIVE_WAY_TIMES`] times (`h` is the response of the run that gave
    /// way). An interactive trial then runs once more as the last attempt, which gives way only
    /// past [`engine::platform::trial::last_limit`]. It takes the queue's last-attempt place
    /// (`pool::Slot::admit`), like any run whose lease holds it. A computation is repeated further,
    /// with a pause, until [`engine::platform::trial::computation_patience`] has passed since it
    /// first gave way: a few writes with pauses between them stop it a few times within a second or
    /// two, and that is not a database that stays busy. Returns the response of the last run: a
    /// trial that still gave way answers 1009 `GAVE_WAY` with `retryAfterMs`, and the client repeats
    /// it.
    fn run(self, call: &Call, route: Route, mut h: Handled) -> Handled {
        use engine::platform::trial::{
            GIVE_WAY_TIMES, REPEAT_PAUSE, computation_patience, giving_way, last_attempt,
            last_limit,
        };
        let gave_way_at = Instant::now();
        for attempt in 1.. {
            if attempt > GIVE_WAY_TIMES {
                match self.class {
                    TrialClass::Interactive if attempt == GIVE_WAY_TIMES + 1 => {}
                    TrialClass::Computation if gave_way_at.elapsed() < computation_patience() => {
                        std::thread::sleep(REPEAT_PAUSE);
                    }
                    TrialClass::Interactive | TrialClass::Computation => break,
                }
            }
            tracing::debug!(base = %self.base, attempt, "пробний прогін поступився записові: повтор");
            // Queue behind the writers it gave way to, with its class's rank, so it waits for
            // earlier trials of that rank; the last attempt waits for the last-attempt place.
            let turn = if attempt > GIVE_WAY_TIMES && self.class == TrialClass::Interactive {
                pool::Turn::LastAttempt
            } else {
                pool::Turn::Trial(engine::platform::writers::Rank::of(self.class))
            };
            let lease =
                call.lease_again(&self.base, route, ReadClass::Fast, turn, self.clock.clone());
            let lease = match lease {
                Ok(lease) => lease,
                Err(e) => return call.refused(&self.parsed, &e),
            };
            let place = lease.holds_place();
            let _held = pool::enter(Some(lease), route);
            let parsed = self.parsed.clone();
            let (again, gave) = giving_way(|| {
                if place {
                    last_attempt(last_limit(), || call.handle(parsed))
                } else {
                    call.handle(parsed)
                }
            });
            h = again;
            if !gave {
                break;
            }
        }
        h
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;
    use crate::jobs;

    /// A warm-up that lasts until the test ends it.
    struct LongWarmup(mpsc::Receiver<()>);

    impl jobs::ServiceJob for LongWarmup {
        fn kind(&self) -> JobKind {
            JobKind::Warmup
        }

        fn base(&self) -> Option<String> {
            None
        }

        fn run(&mut self, _env: &jobs::JobEnv<'_>) -> jobs::Progress {
            // The end of the test (the sender dropped) ends the job too.
            let _ = self.0.recv();
            jobs::Progress::Done
        }
    }

    /// While the server warms up, a message without a session waits for its turn as long as a
    /// write, and no longer than [`ANONYMOUS_WAIT`] afterwards.
    #[test]
    fn a_message_of_a_starting_server_waits_for_the_warm_up() {
        let app = crate::build_app_of(&crate::Edition::BARE, Some(":memory:")).expect("app");
        let conn = app.open_in_memory().expect("db");
        let state = AppState::new(app, conn);
        assert_eq!(state.anonymous_wait(), ANONYMOUS_WAIT);

        let (end, ended) = mpsc::channel();
        assert!(state.services.jobs.submit(LongWarmup(ended)));
        assert_eq!(
            state.anonymous_wait(),
            state.services.pool.limits().write_wait
        );

        drop(end);
        let limit = Duration::from_secs(60);
        assert!(state.services.jobs.wait_for(JobKind::Warmup, None, limit));
        assert_eq!(state.anonymous_wait(), ANONYMOUS_WAIT);
    }
}
