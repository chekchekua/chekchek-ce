//! The dry runs of the tokens that only read: who owns one, and the bounds of such a message.

use engine::App;
use engine::users::TokenAccess;
use rpc_kit::{Item, Message, Request, WireError};
use serde_json::{Value, json};

use crate::auth::Caller;
use crate::services::Services;

use super::plan::trial_of;
use super::token::Presented;

/// Whether the params of one request make it a dry run: `dryRun: true`, read as the dispatcher of
/// the engine reads it (`engine::platform::api::rpc::DispatchParams::take`: only the boolean `true`
/// makes a dry run; a value of another type is 1001 there, and the call runs nothing).
pub fn is_dry_run(params: &Value) -> bool {
    params.get("dryRun") == Some(&Value::Bool(true))
}

/// The owner of a message's trial runs (`crate::dry_runs`): the database and the key their limits
/// count against, which limits apply to the key, and who to name in the log of a rejection. Never
/// the token itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DryRunOwner {
    pub(crate) base: String,
    /// The login session a delegated token names (`delegated/<id>`), the id of a stored agent
    /// token (`stored/<id>`).
    pub(crate) key: String,
    /// A read-only agent token: its dry run must be a separate message of limited size.
    pub(crate) reading: bool,
    /// The user of a delegated token.
    pub(crate) user: Option<String>,
    /// The delegation label of a delegated token.
    pub(crate) label: Option<String>,
}

/// The [`DryRunOwner`] of the trial runs of `presented`: a delegated token is keyed by the login
/// session it names, a stored agent token by its id. A stored token counts as read-only unless its
/// level, read before the plan, is known to be `WRITE`; a level that cannot be read now counts as
/// read-only too, the strict side. `None` for a user or no token: nothing to limit.
pub(crate) fn dry_run_owner(presented: &Presented, caller: &Caller) -> Option<DryRunOwner> {
    match presented {
        Presented::Delegated { base, verdict } => {
            // A message whose token step 0 rejected is answered before the plan, so there is
            // nothing to count.
            let Ok(v) = verdict.as_ref() else {
                return None;
            };
            Some(DryRunOwner {
                base: base.clone(),
                key: format!("delegated/{}", v.session()),
                reading: v.access() == TokenAccess::Read,
                user: Some(v.user().to_string()),
                label: Some(v.label().to_string()),
            })
        }
        Presented::Stored { base, level } => {
            let (id, _) = engine::users::parse_agent_token(caller.token.as_deref()?)?;
            Some(DryRunOwner {
                base: base.clone(),
                key: format!("stored/{}", id.to_ascii_lowercase()),
                reading: *level != Some(TokenAccess::Write),
                user: None,
                label: None,
            })
        }
        Presented::Absent | Presented::Invalid | Presented::Login { .. } => None,
    }
}

/// The size in bytes of one request's params as JSON.
fn params_bytes(request: &Request) -> usize {
    match serde_json::to_vec(request.params()) {
        Ok(bytes) => bytes.len(),
        // A value of the parsed message always serializes; counted as too big if not.
        Err(_) => usize::MAX,
    }
}

/// The limits on trial runs (`crate::dry_runs`; every trial run of every key), checked before the
/// plan and before any database or queue, for those requests of `msg` that are trial runs
/// ([`trial_of`]: a trial or a dry run) of the message's owner ([`dry_run_owner`]):
///
/// 0. a dry run of a read-only agent token must be the only call of its message, with not even
///    reads beside it (a batch runs in one lease of its strongest route), otherwise 1001 on
///    `dryRun`;
/// 1. its params are at most `OBLIK_AGENT_DRY_RUN_KB` (`body_bytes` is the size of the whole
///    message: if that is within the limit, there is nothing to measure), otherwise 1001 on
///    `dryRun`;
/// 2. one message of trial runs per key at a time, 3. the count per minute, 4. the time the key
///    held the write queue in the minute, otherwise 1009 `BUSY` with `retryAfterMs`. A user is not
///    limited: a trial run gives way to every waiting writer (`engine::platform::trial`), and the
///    closing screens request several at once.
///
/// An error is the response to the whole message, and nothing has run. `Ok(Some(ticket))` lets the
/// message through: the key counts as running until the ticket is dropped, and the caller calls
/// [`crate::dry_runs::Ticket::hold`] when the message enters the write queue and holds it. A
/// rejection is logged with its database, key, user and label (never the token). Called on every
/// path by which a message reaches a database's dispatcher: `/rpc` and the channels
/// (`AppState::dispatch_read`), and the tools ([`super::handle_message_as`]).
pub fn limit_dry_runs(
    app: &App,
    sv: &Services,
    msg: Result<&Message, &WireError>,
    presented: &Presented,
    caller: &Caller,
    body_bytes: usize,
) -> Result<Option<crate::dry_runs::Ticket>, WireError> {
    let Ok(message) = msg else {
        return Ok(None);
    };
    let Some(owner) = dry_run_owner(presented, caller) else {
        return Ok(None);
    };
    let tried: Vec<&Request> = message
        .items()
        .iter()
        .filter_map(|item| match item {
            Item::Request(r) if trial_of(app, r).is_some() => Some(r),
            Item::Request(_) | Item::Invalid(_) => None,
        })
        .collect();
    if tried.is_empty() {
        return Ok(None);
    }
    // A read-only token's dry run must be a message by itself (by design): a message is let through
    // once and runs in one lease on the route of its strongest call, so a second dry run beside it
    // would exceed the budget checked at entry, and reads beside it would run in the write queue's
    // lease.
    let reading: Vec<&&Request> = tried
        .iter()
        .filter(|r| owner.reading && is_dry_run(r.params()))
        .collect();
    let items = message.items().len();
    if !reading.is_empty() && items > 1 {
        log_dry_run_refusal(&owner, "batch", tried.len());
        return Err(dry_run_not_alone(items));
    }
    let max = sv.dry_runs.max_bytes();
    if body_bytes > max
        && let Some(bytes) = reading.iter().map(|r| params_bytes(r)).find(|n| *n > max)
    {
        log_dry_run_refusal(&owner, "size", tried.len());
        return Err(dry_run_too_big(max, bytes));
    }
    sv.dry_runs
        .take(&owner.base, &owner.key, tried.len(), sv.now())
        .map_err(|refusal| {
            log_dry_run_refusal(&owner, refusal.reason(), tried.len());
            dry_run_busy(refusal, owner.reading)
        })
}

/// Logs a rejection for exceeding a dry run limit: whose it was (the database; the key, which is a
/// login session or a stored token id; a delegation's user and label), why and how many; never the
/// token or the body.
fn log_dry_run_refusal(owner: &DryRunOwner, reason: &str, dry_runs: usize) {
    tracing::info!(
        baseId = owner.base.as_str(),
        key = owner.key.as_str(),
        userId = owner.user.as_deref(),
        delegation = owner.label.as_deref(),
        reason,
        dry_runs,
        "пробні прогони понад межу: запит відхилено"
    );
}

/// 1001 on `dryRun`: a read-only token's dry run arrived in a batch of `items` calls; it must be
/// sent as a separate request with no other calls.
fn dry_run_not_alone(items: usize) -> WireError {
    let e = engine::FieldError::new(
        "dryRun",
        format!(
            "Пробний запуск з токеном агента лише для читання надсилають окремим запитом, без інших викликів поруч, а в цьому пакеті їх {items}. Надішліть пробний запуск окремо, а читання — іншим запитом"
        ),
    )
    .with_code("TOO_MANY_ITEMS")
    .with_rule("max_items", json!(1));
    WireError::validation(&[e])
}

/// 1001 on `dryRun`: the params of a dry run of a token of reading are past the size.
fn dry_run_too_big(max: usize, bytes: usize) -> WireError {
    let kb = |n: usize| n.div_ceil(1024);
    let e = engine::FieldError::new(
        "dryRun",
        format!(
            "Пробний запуск з токеном агента лише для читання — для документа до {} КБ, а цей виклик — {} КБ. Великий документ перевіряє людина або агент з токеном «Читання і запис»",
            kb(max),
            kb(bytes)
        ),
    )
    .with_code("TOO_LONG")
    .with_rule("max_bytes", json!(max));
    WireError::validation(&[e])
}

/// 1009 `BUSY` with `retryAfterMs` for a rejection by a trial run limit. `reading` is set for a
/// read-only agent token, and the message texts then mention it.
fn dry_run_busy(refusal: crate::dry_runs::Refusal, reading: bool) -> WireError {
    use crate::dry_runs::Refusal;
    let seconds = refusal.retry_after_ms().div_ceil(1000);
    let who = if reading {
        " з токеном агента лише для читання"
    } else {
        ""
    };
    let text = match refusal {
        Refusal::Count { bound, .. } if reading => format!(
            "Забагато пробних запусків запису чи проведення документа{who}: не більше {bound} за хвилину, щоб не гальмувати роботу людей у базі. Повторіть через {seconds} с"
        ),
        Refusal::Count { bound, .. } => format!(
            "Забагато пробних запусків і попередніх розрахунків: не більше {bound} за хвилину, щоб не гальмувати роботу людей у базі. Повторіть через {seconds} с"
        ),
        Refusal::Running => format!(
            "Попередній пробний запуск{who} ще виконується: одночасно — лише один. Повторіть, коли він закінчиться"
        ),
        Refusal::Budget { budget_ms, .. } => format!(
            "Пробні запуски{who} за останню хвилину вже тримали чергу запису бази {} с — це межа, щоб не гальмувати роботу людей у базі. Повторіть через {seconds} с",
            budget_ms.div_ceil(1000)
        ),
        Refusal::Full if reading => format!(
            "Сервер зараз виконує забагато пробних запусків з токенами агентів у цій базі. Повторіть через {seconds} с"
        ),
        Refusal::Full => format!(
            "Сервер зараз виконує забагато пробних запусків у цій базі. Повторіть через {seconds} с"
        ),
    };
    WireError::busy(
        engine::error::BusyKind::Busy.code(),
        text,
        refusal.retry_after_ms(),
    )
}
