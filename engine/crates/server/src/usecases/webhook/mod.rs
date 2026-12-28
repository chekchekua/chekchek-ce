//! `webhook.*` — the calls of the program to the external services (`crate::webhooks`): the address
//! of a service (`webhook.set`), its secret (`webhook.secret.create`), a trial message
//! (`webhook.check`), the delivery of the events begun again (`webhook.delivery.run`) and the buttons
//! a service adds to a document (`webhook.action.run`). The services themselves and their fields are
//! `ext.*` of the engine.

pub mod action_run;
pub mod check;
pub mod delivery_run;
pub mod secret_create;
pub mod set;

use engine::Error;
use engine::ext::service::{Service, ServiceCode, WebhookChange};

use crate::usecases::{Ctx, ServerUseCase};
use crate::webhooks::address::ServiceUrl;

const LABELS: &[(&str, &str)] = &[
    ("service", "Сервіс"),
    ("url", "Адреса для повідомлень"),
    ("action", "Дія"),
    ("doc", "Документ"),
];

/// The database of the call: that of the session, or the single one of a server without login.
fn base_of(ctx: &Ctx<'_>) -> Result<String, Error> {
    match ctx.who() {
        Some(s) => Ok(s.base.clone()),
        None if !ctx.services().is_app_mode() => Ok(crate::auth::SINGLE_BASE.to_string()),
        None => Err(crate::auth::not_logged_in()),
    }
}

/// Where a request to a service goes and what signs it.
struct Way {
    url: ServiceUrl,
    secret: String,
}

/// The way to `service` of the database `base`, whose stored secret is `sealed`; 1006 when the
/// service is off, has no address, or its secret belongs to another database or computer.
fn way_to(
    ctx: &Ctx<'_>,
    base: &str,
    service: &Service,
    sealed: Option<&str>,
) -> Result<Way, Error> {
    let name = &service.user.name;
    if service.user.disabled {
        return Err(Error::business(format!("Сервіс «{name}» вимкнено")));
    }
    let (Some(hook), Some(sealed)) = (&service.webhook, sealed) else {
        return Err(Error::business(format!(
            "Сервісу «{name}» не задано адресу для повідомлень: її задає адміністратор"
        )));
    };
    let secret = ctx
        .services()
        .webhooks
        .sealer()
        .open(base, &service.code, sealed)?
        .ok_or_else(|| {
            Error::business(format!(
                "Секрет підпису сервісу «{name}» належить іншій базі чи іншому комп'ютеру: \
                 адміністратор має замінити його в «Під'єднаних сервісах»"
            ))
        })?;
    Ok(Way {
        url: ServiceUrl::parse(&hook.url).map_err(Error::business)?,
        secret,
    })
}

/// Changes the webhook of the service `code` of the database `base` as the caller of the method `U`.
fn change<U: ServerUseCase>(
    ctx: &Ctx<'_>,
    base: &str,
    code: &ServiceCode,
    change: WebhookChange<'_>,
) -> Result<Service, Error> {
    let (app, actor) = (ctx.app(), ctx.actor());
    ctx.with_base_write(base, |conn| {
        app.change_service_webhook(conn, &actor, U::NAME, code, change)
    })
}
