//! The answers of a whole message that did not run: each of its requests gets the same error with
//! its own id.

use engine::{App, Error, RpcOutput};
use rpc_kit::{Id, Item, Message, ToWire, WireError};
use serde_json::Value;

use crate::services::Services;

use super::is_here;
use super::standing::bound_without_session;

/// The response to a message rejected with `error` before it ran (a dry run limit,
/// [`super::trial::limit_dry_runs`]): every request gets `error`, and what the envelope rejects is answered as
/// usual.
pub fn refused_with(
    app: &App,
    sv: &Services,
    msg: Result<&Message, &WireError>,
    error: &WireError,
) -> RpcOutput {
    RpcOutput {
        response: answer_all(app, sv, msg, error),
        changes: Vec::new(),
    }
}

/// The response to a message whose delegated token step 0 rejected: every request gets the
/// rejection (`answer`; nothing runs, no database is opened). A message over
/// [`super::standing::MAX_BATCH_WITHOUT_SESSION`], however, gets the single −32600 of a message without a session,
/// the same limit as for any other token that names no session.
pub fn refused_by_token(message: &Message, answer: impl FnOnce() -> RpcOutput) -> RpcOutput {
    bound_without_session(message).unwrap_or_else(answer)
}

/// Gives every element of a message the same answer: `error` to each request with an `id` (a
/// notification gets nothing), with what the envelope rejects answered as usual. An unreadable
/// message gets its own error with `id: null`.
fn answer_all(
    app: &App,
    sv: &Services,
    msg: Result<&Message, &WireError>,
    error: &WireError,
) -> Option<Value> {
    match msg {
        Ok(m) => m.respond_ref(|item| match item {
            Item::Request(r) => r.id().map(|id| rpc_kit::failure(id.clone(), error)),
            Item::Invalid(i) => i.answer(|method| is_here(app, sv, method)),
        }),
        Err(envelope) => Some(rpc_kit::failure(Id::null(), envelope)),
    }
}

/// The answers to a message whose call thread failed (`AppState::dispatch_logged`), prepared before
/// the thread starts and shaped like those of [`refused`]: −32603 `INTERNAL` with each request's
/// `id`.
#[derive(Debug, Clone)]
pub struct Fallback {
    items: Vec<FallbackItem>,
    batch: bool,
    unreadable: Option<WireError>,
}

#[derive(Debug, Clone)]
enum FallbackItem {
    Request(Option<Id>),
    Fixed(Option<Value>),
}

impl Fallback {
    /// Prepares the answers to `msg`, as far as they do not depend on how its calls end.
    pub fn of(app: &App, sv: &Services, msg: Result<&Message, &WireError>) -> Fallback {
        match msg {
            Ok(m) => Fallback {
                items: m
                    .items()
                    .iter()
                    .map(|item| match item {
                        Item::Request(r) => FallbackItem::Request(r.id().cloned()),
                        Item::Invalid(i) => {
                            FallbackItem::Fixed(i.answer(|method| is_here(app, sv, method)))
                        }
                    })
                    .collect(),
                batch: m.is_batch(),
                unreadable: None,
            },
            Err(e) => Fallback {
                items: Vec::new(),
                batch: false,
                unreadable: Some(e.clone()),
            },
        }
    }

    /// The response to the message when its thread failed with `detail`.
    pub fn internal(&self, detail: &str) -> RpcOutput {
        let error = WireError::internal(detail);
        let response = match &self.unreadable {
            Some(e) => Some(rpc_kit::failure(Id::null(), e)),
            None => {
                let mut answers = self.items.iter().filter_map(|item| match item {
                    FallbackItem::Request(id) => id.clone().map(|id| rpc_kit::failure(id, &error)),
                    FallbackItem::Fixed(answer) => answer.clone(),
                });
                if self.batch {
                    let all: Vec<Value> = answers.collect();
                    (!all.is_empty()).then_some(Value::Array(all))
                } else {
                    answers.next()
                }
            }
        };
        RpcOutput {
            response,
            changes: Vec::new(),
        }
    }
}

/// The response to a message rejected before it ran (its database stayed busy for the whole queue
/// wait): every request gets the error and nothing is done; what the envelope rejects is answered
/// as usual.
pub fn refused(
    app: &App,
    sv: &Services,
    msg: Result<&Message, &WireError>,
    e: &Error,
) -> RpcOutput {
    RpcOutput {
        response: answer_all(app, sv, msg, &e.to_wire()),
        changes: Vec::new(),
    }
}
