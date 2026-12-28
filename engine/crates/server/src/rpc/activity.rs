//! Which calls are what the user did: they renew the session and show in the activity of the user,
//! while a call the client made on its own (`background`) and the reads of [`super::features`] do
//! not.

use engine::Error;
use serde_json::{Map, Value};

use super::features::NOT_ACTIVITY;

/// Whether a call of `method` is an activity of the user (renews `last_seen_at`).
pub fn is_activity(method: &str) -> bool {
    !NOT_ACTIVITY.contains(&method)
}

/// The dispatcher param that marks a call the client made without the user: `background: true`,
/// such as a re-read on a timer or after someone else's change. Whatever its method, such a call is
/// not user activity: it renews neither `last_seen_at` nor the session's idle time. As with
/// `requestId`, the dispatcher removes it from `params` before the method (server or engine) sees
/// them, so a repeat of a stored call matches whether or not it was marked.
pub const BACKGROUND: &str = "background";

/// Removes [`BACKGROUND`] from one request's params (`None` if the request has none). `true` means
/// a call made without the user; absent, `null` or `false` means an ordinary call. Any other value
/// is 1001 on the field.
pub fn take_background(params: Option<&mut Map<String, Value>>) -> Result<bool, Error> {
    let Some(params) = params else {
        return Ok(false);
    };
    match params.remove(BACKGROUND) {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Ok(false),
        Some(Value::Bool(true)) => Ok(true),
        Some(_) => Err(Error::field(
            BACKGROUND,
            "Фоновий виклик (background) — true або false",
        )),
    }
}

/// Whether one request is an activity of the user: neither a method of [`NOT_ACTIVITY`] nor
/// marked [`BACKGROUND`].
pub fn is_activity_call(method: &str, background: bool) -> bool {
    !background && is_activity(method)
}
