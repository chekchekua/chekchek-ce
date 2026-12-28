//! `events.since {consumer, cursor?, limit?}` — the events after `cursor`, oldest first
//! ([`crate::platform::events`]).
//!
//! * Without `cursor`: after what the consumer confirmed last (`events.ack`), so a service needs no
//!   storage of its own.
//! * `cursor` of the answer confirms the whole page; each event has its own cursor to confirm a
//!   part of it. `more: true` — read on from it.
//! * One event `RESYNC`: the place is not in the log (a new consumer, a consumer behind the
//!   retention, a database that was reset or restored). The service reads everything it keeps
//!   again, then confirms the cursor of the answer.
//!
//! **Permissions**: «Налаштування програми», because a consumer makes the database keep its events;
//! an external service reads the consumer under its own code whatever its role is. The events of the documents and cards the caller may not see are left out.

use schemars::JsonSchema;
use serde::Serialize;

use crate::error::Result;
use crate::platform::events::EventRecord;
use crate::usecase::Query;

/// The most events of one answer.
pub const MAX_LIMIT: usize = 500;

/// The events of an answer without `limit`.
const DEFAULT_LIMIT: usize = 100;

crate::input! {
    #[derive(Debug)]
    pub struct EventsSinceInput {
        consumer: ["trim", "required", "string", {"max_length": 40}],
        cursor: ["trim", "string", {"max_length": 80}],
        limit: ["integer", {"number_between": [1, 500]}],
    }
}

// The events of the consumer (the module docs). No doc comments: they go into `rpc.discover`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EventsSinceOutput {
    pub events: Vec<EventRecord>,
    pub cursor: String,
    pub more: bool,
}

pub struct EventsSince;

impl Query for EventsSince {
    const NAME: &'static str = "events.since";
    const SINCE: &'static str = crate::usecase::API_NEXT;
    const ACCESS: crate::usecase::Access = crate::usecase::Access::self_or(
        &crate::platform::access::SETTINGS,
        crate::usecase::Subject::Service("consumer"),
    );
    const DESCRIPTION: &'static str = "Події обліку після курсора";
    const DETAILS: &'static str = "Для зовнішнього сервісу. Споживача реєструє events.ack. Без cursor — після останнього підтвердженого. RESYNC — подій бракує: перечитати все й підтвердити cursor. Невідомий вид події пропускайте. by — чий виклик.";
    const PAGING: Option<crate::usecase::Paging> = Some(crate::usecase::Paging::Cursor {
        param: "cursor",
        next: "cursor",
        limit_max: Some(500),
    });
    const LABELS: &'static [(&'static str, &'static str)] = &[
        ("consumer", "Код споживача"),
        ("cursor", "Курсор подій"),
        ("limit", "Скільки подій"),
    ];
    type Speed = crate::usecase::Fast;
    type Input = EventsSinceInput;
    type Output = EventsSinceOutput;

    fn result_schema() -> Option<serde_json::Value> {
        crate::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: EventsSinceInput,
        ctx: &dyn crate::InteractiveReads,
    ) -> Result<EventsSinceOutput> {
        let from = super::cursor(input.cursor)?;
        let limit = match input.limit {
            Some(limit) => usize::try_from(limit).map_err(crate::Error::internal)?,
            None => DEFAULT_LIMIT,
        };

        let page = ctx.events_of(&input.consumer, from, limit)?;

        Ok(EventsSinceOutput {
            events: page.events,
            cursor: page.cursor.to_string(),
            more: page.more,
        })
    }
}
