//! What a database restored from a copy (`infobase.restore`) keeps of its external services: their
//! standing right before the restore ([`export`]), written into the copy ([`crate::users::keep_withdrawn`]). The copy may be
//! older than the day an administrator switched a service off or took an address away, and the
//! program would send the events of the books there again.

use kernel::Id;
use rusqlite::{Connection, params};

use crate::ctx::{Actor, now_ts};
use crate::error::Result;
use crate::platform::events::consumers;
use crate::platform::stamp::Stamp;
use crate::platform::write_guard::platform_write;
use crate::users::{export_tokens, table_exists};

/// The webhook of a service as it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
struct StoredWebhook {
    url: String,
    /// Sealed for this database: it opens in the restored copy too.
    secret: Option<String>,
    failing_since: Option<String>,
    stopped_at: Option<String>,
}

/// A service of the database before the restore.
#[derive(Debug, Clone)]
pub struct Standing {
    code: String,
    pub(crate) user: Id,
    pub(crate) disabled: bool,
    /// The ids of the tokens that are not revoked.
    pub(crate) tokens: Vec<String>,
    webhook: Option<StoredWebhook>,
}

/// The services of the database as they are now; none in a database made before there were any.
pub fn export(conn: &Connection) -> Result<Vec<Standing>> {
    if !table_exists(conn, super::tables::SERVICES)? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare_cached(
        "SELECT s.code, s.user_id, u.disabled, s.webhook_url, s.webhook_secret,
                s.webhook_failing_since, s.webhook_stopped_at
         FROM sys_core_services s JOIN pri_core_users u ON u.id = s.user_id
         ORDER BY s.code",
    )?;
    let rows = stmt.query_map([], |r| {
        let url: Option<String> = r.get(3)?;
        let (secret, failing_since, stopped_at) = (r.get(4)?, r.get(5)?, r.get(6)?);
        Ok(Standing {
            code: r.get(0)?,
            user: r.get(1)?,
            disabled: r.get(2)?,
            tokens: Vec::new(),
            webhook: url.map(|url| StoredWebhook {
                url,
                secret,
                failing_since,
                stopped_at,
            }),
        })
    })?;
    let mut services: Vec<Standing> = rows.collect::<rusqlite::Result<_>>()?;
    for service in &mut services {
        service.tokens = export_tokens(conn, &service.user)?
            .into_iter()
            .filter(|t| t.revoked_at.is_none())
            .map(|t| t.id)
            .collect();
    }
    Ok(services)
}

/// Gives every service of the restored copy the webhook it had before the restore (`before`), or
/// none if it had none, also when the service itself was not there. Returns how many addresses of
/// the copy were removed or replaced.
pub(crate) fn keep_webhooks(conn: &Connection, before: &[Standing], by: &Actor) -> Result<usize> {
    let now = Stamp::now();
    let mut withdrawn = 0;
    for service in export(conn)? {
        let today = before
            .iter()
            .find(|s| s.code == service.code && s.user == service.user)
            .and_then(|s| s.webhook.as_ref());
        if today == service.webhook.as_ref() {
            continue;
        }
        let code = &service.code;
        platform_write(|| {
            conn.execute(
                "UPDATE sys_core_services
                 SET webhook_url = ?2, webhook_secret = ?3, webhook_failing_since = ?4,
                     webhook_stopped_at = ?5, updated_at = ?6
                 WHERE code = ?1",
                params![
                    code,
                    today.map(|w| &w.url),
                    today.and_then(|w| w.secret.as_ref()),
                    today.and_then(|w| w.failing_since.as_ref()),
                    today.and_then(|w| w.stopped_at.as_ref()),
                    now_ts()
                ],
            )
        })?;
        let url = service.webhook.map(|w| w.url);
        if url.is_some() && url.as_ref() != today.map(|w| &w.url) {
            withdrawn += 1;
        }

        // The log is read under the code of the service by its own user, or not at all.
        let user = Some(&service.user);
        let foreign = consumers::find(conn, code)?.is_some_and(|c| c.user.as_ref() != user);
        if today.is_none() || foreign {
            consumers::remove(conn, code, now)?;
        }
        if today.is_some() {
            consumers::register(conn, code, user, by, now)?;
            consumers::forget_failures(conn, code)?;
        }
    }
    Ok(withdrawn)
}
