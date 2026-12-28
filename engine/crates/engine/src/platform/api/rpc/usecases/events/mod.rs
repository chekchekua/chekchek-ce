//! `events.*` — the event log of the engine for outside services ([`crate::platform::events`]):
//! `events.since` reads it, `events.ack` registers a consumer and confirms what it has handled.

mod ack;
mod since;

pub use ack::{EventsAck, EventsAckInput, EventsAckOutput};
pub use since::{EventsSince, EventsSinceInput, EventsSinceOutput, MAX_LIMIT};

use crate::app::CoreBuilder;
use crate::error::{Error, Result};
use crate::platform::events::{EventCursor, NotACursor};

pub(crate) fn register(app: &mut CoreBuilder<'_>) {
    app.usecase(EventsSince).usecase(EventsAck);
}

/// The parameter `cursor`: an error of the field if the text is not a cursor.
fn cursor(text: Option<String>) -> Result<Option<EventCursor>> {
    text.map(|text| text.parse())
        .transpose()
        .map_err(|e: NotACursor| Error::field("cursor", e.to_string()))
}
