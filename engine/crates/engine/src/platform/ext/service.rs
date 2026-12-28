//! The registry of the external services: `ext.service.create`, `ext.service.list`,
//! `ext.serviceToken.create`.
//!
//! A service is a user of the kind «Сервіс» ([`UserKind::Service`]) with roles of the database
//! (`ext.service.create`, `access.userRoles.set`): they decide what it reads, saves and posts, and
//! every entry of the books it causes is still computed by the accounting module. Without roles
//! named it is an «Адміністратор». It has no password and no login session: it calls the API with
//! its token, which has the limits of every agent token ([`crate::platform::api::access`]):
//! administration (users, tokens, databases) and actions outside the program are never open to it,
//! whatever its roles are. `user.disable` switches a service off at once.

use rusqlite::{OptionalExtension, params};
use schemars::JsonSchema;
use serde::Serialize;

use crate::audit::AuditEntity;
use crate::ctx::{ReadCtx, WriteCtx, now_ts};
use crate::error::{AuthErrorKind, Error, Result};
use crate::platform::write_guard::platform_write;
use crate::users::{IssuedAgentToken, User};

#[cfg(doc)]
use crate::users::UserKind;

/// The version of the module contract that this build serves to the external services
/// (`module_sdk::SDK_VERSION`: the test `the_contract_of_the_services_is_that_of_the_sdk` of the
/// server compares them).
pub const CONTRACT: (u32, u32) = (2, 0);

/// The code of a service: it begins the key of every value of the service
/// (`ext.<code>.<field>`). Latin lowercase letters, digits and `_`, from 2 to 32 characters.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(transparent)]
pub struct ServiceCode(String);

impl ServiceCode {
    pub fn parse(text: &str) -> Option<ServiceCode> {
        let ok = (2..=32).contains(&text.len())
            && text.starts_with(|c: char| c.is_ascii_lowercase())
            && text
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        ok.then(|| ServiceCode(text.to_string()))
    }

    /// The code from the parameter `field` of a method (1001 when it is not a code).
    pub fn of_param(field: &str, text: &str) -> Result<ServiceCode> {
        ServiceCode::parse(text).ok_or_else(|| {
            Error::field(
                field,
                "Код сервісу — від 2 до 32 малих латинських літер, цифр і «_», починається з літери",
            )
        })
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ServiceCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The state of the webhook of a service, without its secret.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ServiceWebhook")]
pub struct Webhook {
    pub url: String,
    /// Since when the delivery fails.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failing_since: Option<String>,
    /// When the attempts stopped: the events are not delivered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<String>,
}

/// A registered service (`ext.service.list`).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ExtService")]
pub struct Service {
    pub code: String,
    /// The user of the service: its name is the name of the service, and a disabled user is a
    /// service that is off.
    pub user: User,
    /// The version of the module contract the service was written for (`1.0`).
    pub contract: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webhook: Option<Webhook>,
    pub created_at: String,
}

/// What `ext.service.create` registers.
#[derive(Debug, Clone)]
pub struct NewService {
    pub code: ServiceCode,
    pub name: String,
    /// The contract the service was written for; `None` is that of this build.
    pub contract: Option<String>,
    /// The codes of its roles; `None` is «Адміністратор».
    pub roles: Option<Vec<String>>,
}

/// A change of the webhook of a service. A secret is always sealed: the key is the server's. Any
/// change but the removal starts the delivery anew, without a pause.
#[derive(Debug, Clone, Copy)]
pub enum WebhookChange<'a> {
    /// The address; `secret: None` keeps the secret there is.
    Address {
        url: &'a str,
        secret: Option<&'a str>,
    },
    /// No address and no secret: the program sends nothing.
    Remove,
    /// Another secret for the same address.
    Secret(&'a str),
    /// The same address and secret: the attempts begin again.
    Retry,
}

impl WebhookChange<'_> {
    /// The action in the journal of changes.
    pub(crate) fn action(self) -> &'static str {
        match self {
            WebhookChange::Address { .. } | WebhookChange::Remove => "WEBHOOK_SET",
            WebhookChange::Secret(_) => "WEBHOOK_SECRET",
            WebhookChange::Retry => "WEBHOOK_RETRY",
        }
    }
}

/// The `major.minor` of a contract version; `None` when it is not two numbers, which the caller
/// reports.
fn contract_version(text: &str) -> Option<(u32, u32)> {
    let (major, minor) = text.split_once('.')?;
    Some((major.parse().ok()?, minor.parse().ok()?))
}

/// The error of a contract version this build does not serve: the major version of the build and
/// the one before it are served, a newer minor of the same major is not.
fn check_contract(text: &str) -> Result<()> {
    let Some((major, minor)) = contract_version(text) else {
        return Err(Error::field(
            "contract",
            "Версія контракту — два числа через крапку, наприклад 1.0",
        ));
    };
    let (served, served_minor) = CONTRACT;
    let same = major == served && minor <= served_minor;
    let previous = major >= 1 && major.checked_add(1) == Some(served);
    if same || previous {
        return Ok(());
    }
    Err(Error::field(
        "contract",
        format!(
            "Програма підтримує контракт {served}.{served_minor}, а сервіс написано для {text}"
        ),
    ))
}

type Row = (
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    String,
);

const COLS: &str = "code, user_id, contract, webhook_url, webhook_failing_since, \
                    webhook_stopped_at, created_at";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
    ))
}

impl ReadCtx<'_> {
    fn service_of(&self, row: Row) -> Result<Service> {
        let (code, user, contract, url, since, stopped, created_at) = row;
        let user = kernel::Id::parse(&user)
            .map_err(|_| Error::internal(format!("сервіс «{code}»: некоректний користувач")))?;
        Ok(Service {
            user: self.user(&user)?,
            code,
            contract,
            webhook: url.map(|url| Webhook {
                url,
                failing_since: since,
                stopped_at: stopped,
            }),
            created_at,
        })
    }

    /// The registered services by code.
    pub fn services(&self) -> Result<Vec<Service>> {
        let mut stmt = self.conn().prepare_cached(&format!(
            "SELECT {COLS} FROM sys_core_services ORDER BY code"
        ))?;
        let rows = stmt
            .query_map([], row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter().map(|r| self.service_of(r)).collect()
    }

    /// A service by its code, if registered.
    pub fn service_opt(&self, code: &str) -> Result<Option<Service>> {
        self.conn()
            .prepare_cached(&format!(
                "SELECT {COLS} FROM sys_core_services WHERE code = ?1"
            ))?
            .query_row([code], row)
            .optional()?
            .map(|r| self.service_of(r))
            .transpose()
    }

    /// The sealed secret of the webhook of a service (`None`: no webhook). Only the server opens
    /// it: the key is not in the database.
    pub fn service_webhook_secret(&self, code: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .prepare_cached("SELECT webhook_secret FROM sys_core_services WHERE code = ?1")?
            .query_row([code], |r| r.get::<_, Option<String>>(0))
            .optional()?
            .flatten())
    }

    /// A service by its code (1004 when not registered).
    pub fn ext_service(&self, code: &str) -> Result<Service> {
        self.service_opt(code)?.ok_or_else(|| {
            Error::not_found("service", code, format!("Сервіс «{code}» не зареєстровано"))
        })
    }
}

impl WriteCtx<'_> {
    /// Registers a service and issues its first token (`ext.service.create`). Only a person with
    /// «Користувачі й ролі» gets here: the method declares that permission and the effect
    /// `ACCESS`, which no token has.
    pub(crate) fn register_service(&mut self, new: &NewService) -> Result<IssuedAgentToken> {
        let contract = match &new.contract {
            Some(text) => text.clone(),
            None => format!("{}.{}", CONTRACT.0, CONTRACT.1),
        };
        let mut errors = Vec::new();
        let free = match self.read().service_opt(new.code.as_str())? {
            None => Ok(()),
            Some(_) => Err(Error::field(
                "code",
                format!("Сервіс з кодом «{}» уже зареєстровано", new.code),
            )),
        };
        for check in [
            free,
            check_contract(&contract),
            self.service_name(&new.name).map(drop),
        ] {
            match check {
                Err(Error::Validation { messages }) => errors.extend(messages),
                other => other?,
            }
        }
        Error::check(errors)?;

        let user = self.create_service_user(&new.name, new.roles.as_deref())?;
        let now = now_ts();
        platform_write(|| {
            self.conn().execute(
                "INSERT INTO sys_core_services(code, user_id, contract, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?4)",
                params![new.code.as_str(), user.id, contract, now],
            )
        })?;
        self.issue_service_token(&user, &new.code)
    }

    /// Issues a new token of a service and revokes the ones before it
    /// (`ext.serviceToken.create`).
    pub(crate) fn renew_service_token(&mut self, code: &ServiceCode) -> Result<IssuedAgentToken> {
        let user = self.read().ext_service(code.as_str())?.user;
        for token in self.read().agent_tokens(Some(&user.id), false)? {
            self.revoke_agent_token(&token.id)?;
        }
        self.issue_service_token(&user, code)
    }

    /// Changes the webhook of a service (`webhook.*` of the server). The state of the delivery
    /// starts anew.
    pub(crate) fn change_service_webhook(
        &mut self,
        code: &ServiceCode,
        change: WebhookChange<'_>,
    ) -> Result<Service> {
        let before = self.read().ext_service(code.as_str())?;
        let stored = self.read().service_webhook_secret(code.as_str())?;
        let name = &before.user.name;
        let no_address = || {
            Error::business(format!(
                "Сервісу «{name}» не задано адресу для повідомлень. Спершу задайте її"
            ))
        };
        let old_url = before.webhook.as_ref().map(|w| w.url.as_str());
        let (url, secret) = match change {
            WebhookChange::Remove => (None, None),
            WebhookChange::Address { url, secret } => {
                let secret = secret.or(stored.as_deref()).ok_or_else(|| {
                    Error::business(format!(
                        "Адресу сервісу «{name}» щойно прибрали. Задайте її ще раз"
                    ))
                })?;
                (Some(url), Some(secret))
            }
            WebhookChange::Secret(secret) => (Some(old_url.ok_or_else(no_address)?), Some(secret)),
            WebhookChange::Retry if before.user.disabled => {
                return Err(Error::business(format!(
                    "Сервіс «{name}» вимкнено. Спершу увімкніть його"
                )));
            }
            WebhookChange::Retry => (Some(old_url.ok_or_else(no_address)?), stored.as_deref()),
        };

        platform_write(|| {
            self.conn().execute(
                "UPDATE sys_core_services
                 SET webhook_url = ?2, webhook_secret = ?3, webhook_failing_since = NULL,
                     webhook_stopped_at = NULL, updated_at = ?4
                 WHERE code = ?1",
                params![code.as_str(), url, secret, now_ts()],
            )
        })?;
        let after = self.read().ext_service(code.as_str())?;
        super::delivery::listen(self, &after, url.is_some())?;

        // The secret is never in the journal, sealed or not.
        let url_of = |s: &Service| s.webhook.as_ref().map(|w| w.url.clone());
        let details = match change {
            WebhookChange::Address { .. } | WebhookChange::Remove => serde_json::json!({
                "before": {"url": url_of(&before)},
                "after": {"url": url_of(&after)},
            }),
            WebhookChange::Secret(_) | WebhookChange::Retry => serde_json::json!({}),
        };
        self.audit_entry(crate::audit::AuditEntry {
            action: change.action(),
            entity: AuditEntity::Service.into(),
            entity_id: after.user.id.to_string(),
            object_type: "service".into(),
            label: after.user.name.clone(),
            org: None,
            version: None,
            details,
        })?;
        Ok(after)
    }

    /// Whether the caller may change the declarations of `service`: the service itself, or a
    /// person (the method requires «Користувачі й ролі»). An AI agent acts for a person, but the
    /// forms of everyone are not its to change.
    pub(crate) fn check_declares(&self, service: &ServiceCode) -> Result<()> {
        self.read().ext_service(service.as_str())?;
        let Some(grant) = &self.actor().agent else {
            return Ok(());
        };
        let refusal = match grant.service() {
            Some(own) if own == service.as_str() => return Ok(()),
            Some(_) => "Сервіс оголошує лише власні поля й дії",
            None => "Поля й дії сервісу оголошує сам сервіс або адміністратор, а не ШІ-агент",
        };
        Err(Error::auth(AuthErrorKind::Forbidden, refusal))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_short_lowercase_latin() {
        for good in ["crm", "bi_2", "wms_kyiv"] {
            assert_eq!(ServiceCode::parse(good).unwrap().as_str(), good);
        }
        for bad in [
            "",
            "c",
            "CRM",
            "1c",
            "_crm",
            "crm.x",
            "crm-x",
            "срм",
            &"a".repeat(33),
        ] {
            assert_eq!(ServiceCode::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_contract_of_this_major_version_or_the_one_before_is_served() {
        for served in ["2.0", "1.0"] {
            check_contract(served).unwrap();
        }
        for refused in ["2.1", "3.0", "0.9", "2", "x.y", ""] {
            assert!(check_contract(refused).is_err(), "{refused}");
        }
    }
}
