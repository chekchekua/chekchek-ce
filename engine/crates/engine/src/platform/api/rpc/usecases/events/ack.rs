//! `events.ack {consumer, cursor?}` — a service confirms the events it has handled
//! ([`crate::platform::events`]).
//!
//! * Without `cursor`: registers the consumer `consumer` for the caller. From now on the database
//!   keeps its events for it; the first `events.since` answers `RESYNC`. A registered consumer is
//!   left as it is.
//! * With `cursor`: everything through it is confirmed, so `events.since` goes on after it and the
//!   database may forget it. The confirmed place never moves back, so a repeated or late
//!   confirmation is safe.
//!
//! The answer is the confirmed cursor; there is none until the first confirmation. The registration
//! is in the journal of changes, the confirmations are not.

use schemars::JsonSchema;
use serde::Serialize;

use crate::ctx::WriteCtx;
use crate::error::Result;
use crate::usecase::{Code, Command};

crate::input! {
    #[derive(Debug)]
    pub struct EventsAckInput {
        consumer: ["trim", "required", "string", {"max_length": 40}, {"like": "^[a-z][a-z0-9_.-]*$"}],
        cursor: ["trim", "string", {"max_length": 80}],
    }
}

// The confirmed place of the consumer. No doc comments: they go into `rpc.discover`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EventsAckOutput {
    pub consumer: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

pub struct EventsAck;

impl Command for EventsAck {
    const EFFECT: crate::usecase::WriteEffect = crate::usecase::WriteEffect::Data;
    const NAME: &'static str = "events.ack";
    const SINCE: &'static str = crate::usecase::API_NEXT;
    /// A consumer makes the database keep its events. The one under the code of a service is its
    /// own, whatever its role is.
    const ACCESS: crate::usecase::Access = crate::usecase::Access::self_or(
        &crate::platform::access::SETTINGS,
        crate::usecase::Subject::Service("consumer"),
    );
    const DESCRIPTION: &'static str = "Підтвердження прочитаних подій";
    const DETAILS: &'static str = "Без cursor — зареєструвати споживача. З cursor — підтвердити все до нього включно; назад курсор не рухається, тож повтор безпечний.";
    const API_ONLY: Option<&'static str> =
        Some("Виклик зовнішнього сервісу, який читає події: бухгалтер їх не підтверджує.");
    const LABELS: &'static [(&'static str, &'static str)] =
        &[("consumer", "Код споживача"), ("cursor", "Курсор подій")];
    type Input = EventsAckInput;
    type Output = Code;

    fn result_schema() -> Option<serde_json::Value> {
        crate::usecase::result_schema_of::<EventsAckOutput>()
    }

    fn respond(&self, done: &Code, ctx: &dyn crate::InteractiveReads) -> Result<serde_json::Value> {
        let consumer = ctx.event_consumer(done.as_str())?;
        Ok(serde_json::to_value(EventsAckOutput {
            consumer: consumer.code,
            cursor: consumer.position.map(|p| p.to_string()),
        })?)
    }

    fn execute(&self, input: EventsAckInput, ctx: &mut WriteCtx<'_>) -> Result<Code> {
        let code = Code::new(input.consumer)?;
        match super::cursor(input.cursor)? {
            None => ctx.register_event_consumer(code.as_str())?,
            Some(cursor) => ctx.confirm_events(code.as_str(), &cursor)?,
        }
        Ok(code)
    }
}
