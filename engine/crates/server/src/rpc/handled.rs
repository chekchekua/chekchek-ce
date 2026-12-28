//! What a message leaves besides its response, and the work that runs after its lease.

use engine::{Actor, App, Error, RpcOutput};
use rpc_kit::{Id, ToWire};
use serde_json::Value;

use crate::auth::SessionInfo;
use crate::logging::CallMeta;
use crate::services::Services;
use crate::usecases;

/// What one message produced besides the response.
#[derive(Default)]
pub struct Handled {
    pub output: RpcOutput,
    /// `server.shutdown` was called.
    pub shutdown: bool,
    /// Work to run after the call, holding no database mutex; its result replaces the response to
    /// its request ([`Handled::run_deferred`]).
    pub deferred: Vec<(Option<Awaiting>, usecases::Deferred)>,
    /// The answers of documents left for after the commit: completed on a read
    /// connection once the message gave its lease back ([`Handled::complete_answers`]).
    pub answers: Vec<(Option<Awaiting>, LaterAnswer)>,
    /// The long writes the message started: driven to their end on the queue of the
    /// server once the message gave its lease back ([`Handled::complete_jobs`]).
    pub jobs: Vec<(Option<Awaiting>, LaterAnswer)>,
    /// Who made each request in the message and what it changed, in request order (for the request
    /// log, `crate::logging::RequestLog`); empty for a message that is not JSON or is an empty
    /// batch.
    pub calls: Vec<CallMeta>,
    /// How many requests of the message are answered so far: the place of the next answer
    /// ([`Awaiting`]).
    pub(crate) answered: usize,
    /// The caller's session as the request log shows it for an element answered before the session
    /// is checked (an invalid request, an unknown method). Read once per message, renewing nothing
    /// ([`super::engine_path::note_caller`]).
    pub(crate) logged_caller: Option<Option<SessionInfo>>,
    /// Fresh artifact answers left as placeholders in `output` (`crate::artifacts`); they are
    /// inlined for every caller except the `/rpc` route ([`super::handle_parsed_with`]).
    pub(crate) baked: Vec<crate::artifacts::BakedAnswer>,
}

impl std::fmt::Debug for Handled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Handled")
            .field("output", &self.output)
            .field("shutdown", &self.shutdown)
            .field("deferred", &self.deferred.len())
            .field("answers", &self.answers.len())
            .field("calls", &self.calls)
            .field("baked", &self.baked.len())
            .finish()
    }
}

/// A request whose response stands in for a later one: its `id` and the place of its response among
/// those of the message. The place, not the `id`, finds the response: a client may give one `id` to
/// two requests of a batch, and each of them still gets its own answer.
#[derive(Debug)]
pub struct Awaiting {
    id: Id,
    place: usize,
}

impl Handled {
    /// The request `id` being handled now, as a later answer finds it; `None` for a notification.
    pub(super) fn awaiting(&self, id: Option<&Id>) -> Option<Awaiting> {
        id.map(|id| Awaiting {
            id: id.clone(),
            place: self.answered,
        })
    }

    /// Runs the deferred work (holding no database mutex) and puts each result into the response to
    /// its request; a notification (no id) gets no response either way.
    pub fn run_deferred(&mut self) {
        for (request, job) in std::mem::take(&mut self.deferred) {
            // A secret serialized by this work marks the response, as one serialized by the call
            // would: the message is then never compressed, whichever request it answers.
            let witness = engine::usecase::Witness::start();
            let result = job();
            if witness.saw_secret() {
                for call in &mut self.calls {
                    call.secret = true;
                }
            }
            let Some(request) = request else { continue };
            self.replace_answer(request, result);
        }
    }

    /// Completes the work deferred until after the message's lease ([`LaterAnswer`]), once the
    /// lease is given back, so the write connection can serve the next writer meanwhile. An answer
    /// left for after the commit is completed on a read connection of its database
    /// (`App::complete_answer`). If the database cannot be read right now (busy past the limit or
    /// being closed), the client gets the document as committed or the command's receipt, because
    /// the call did succeed. A read's export of personal data is recorded in a short write before
    /// the file is handed out (`App::record_export`); if recording fails, the call returns that
    /// error.
    pub fn complete_answers(&mut self, app: &App, sv: &Services) {
        for (request, later) in std::mem::take(&mut self.answers) {
            let LaterAnswer {
                base, actor, work, ..
            } = later;
            // The whole point: the write connection serves the next writer meanwhile.
            debug_assert!(
                !crate::pool::holds_write(&base),
                "the answer of a call is completed under the write lease"
            );
            match work {
                Later::Answer(pending) => {
                    let answer = match sv.with_base_read(app, &base, |conn| {
                        app.complete_answer(conn, &actor, &pending)
                    }) {
                        Ok(answer) => Ok(answer),
                        Err(e) => {
                            tracing::warn!(
                                base = %base,
                                code = e.code(),
                                "відповідь запису без стану форми: {e}"
                            );
                            pending.bare()
                        }
                    };
                    if let Some(request) = request {
                        self.replace_answer(request, answer);
                    }
                }
                // kept apart by [`Handled::keep`]
                Later::Job(_) | Later::Started(_) => {}
                Later::Export(receipt) => {
                    let recorded = sv.with_base_write(app, &base, |conn| {
                        app.record_export(conn, &actor, &receipt)
                    });
                    if let (Err(e), Some(request)) = (recorded, request) {
                        self.replace_answer(request, Err(e));
                    }
                }
            }
        }
    }

    /// Keeps what the request being handled left for after the lease: the started long writes
    /// apart, for [`Handled::complete_jobs`].
    pub(super) fn keep(&mut self, later: Vec<LaterAnswer>) {
        for l in later {
            let kept = (self.awaiting(l.id.as_ref()), l);
            if matches!(kept.1.work, Later::Job(_) | Later::Started(_)) {
                self.jobs.push(kept);
            } else {
                self.answers.push(kept);
            }
        }
    }

    /// Waits for the long writes the message started ([`crate::steps::wait`]) and puts each result
    /// in as the response to its request. It runs after the message's lease, so their steps take
    /// the writer one at a time. A computation in parts that the message started is queued, and its
    /// request is answered with the task in its current state ([`crate::steps::started`]).
    pub fn complete_jobs(&mut self, app: &App, server: &crate::jobs::Server) {
        for (request, later) in std::mem::take(&mut self.jobs) {
            let LaterAnswer { base, work, .. } = later;
            debug_assert!(
                !crate::pool::holds_write(&base),
                "the steps of a task are waited for under the write lease"
            );
            let result = match work {
                // A notification (no id) is driven to its end too, unanswered.
                Later::Job(job) => crate::steps::wait(server, app, &base, job),
                Later::Started(job) => crate::steps::started(server, app, &base, job),
                Later::Answer(_) | Later::Export(_) => continue,
            };
            if let Some(request) = request {
                self.replace_answer(request, result);
            }
        }
    }

    /// Puts `result` as the answer to `request` of the message.
    fn replace_answer(&mut self, request: Awaiting, result: Result<Value, Error>) {
        let Awaiting { id, place } = request;
        let Some(replacement) = rpc_kit::answer(Some(id), result.map_err(|e| e.to_wire())) else {
            return;
        };
        let stand_in = match self.output.response.as_mut() {
            Some(Value::Array(items)) => items.get_mut(place),
            Some(item @ Value::Object(_)) => Some(item),
            Some(_) | None => None,
        };
        debug_assert!(
            stand_in
                .as_ref()
                .is_some_and(|r| r["id"] == replacement["id"]),
            "the answer at place {place} is not of the request it is replaced for"
        );
        if let Some(stand_in) = stand_in {
            *stand_in = replacement;
        }
    }
}

/// Work of a request deferred until after its message's lease. It is either the answer for a
/// document or a command, left for after the commit, or the record of a personal data export
/// (`Receipt::File`), both completed by [`Handled::complete_answers`]; or it is a long write the
/// request started, which [`Handled::complete_jobs`] waits for.
pub struct LaterAnswer {
    pub(super) id: Option<Id>,
    pub(super) base: String,
    pub(super) actor: Actor,
    pub(super) work: Later,
}

/// What [`LaterAnswer`] does.
pub(super) enum Later {
    /// Completes the answer on a read connection.
    Answer(engine::usecase::PendingAnswer),
    /// Records the export on the writer; the answer is refused when the record fails.
    Export(engine::rpc::ExportReceipt),
    /// Waits for the end of a long write the request started (`crate::steps`): its steps run
    /// on the queue of the server, the answer is its result ([`Handled::complete_jobs`]).
    Job(engine::kernel::Id),
    /// Queues the parts of a computation the request started (`<name>.start`) and answers with the
    /// task in its current state; the caller follows it with `job.get`
    /// ([`Handled::complete_jobs`]).
    Started(engine::kernel::Id),
}
