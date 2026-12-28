//! The saved session of a volume seeding: this module's table `sys_demo_sessions`, one row per
//! seeded organization. `demo.seed` with a volume writes it after every call, and `demo.extend`
//! reads it to continue the database from its cursor. A database seeded with the volume off has no
//! row.

use module_sdk_ledger::demo::{Demo, DemoState, GEN_VERSION};
use module_sdk_ledger::own;
use module_sdk_ledger::prelude::*;

/// The table of the module.
// `state` is the serde form of `module_sdk_ledger::demo::DemoState` (plan, cursor, roles, values,
// dues, months kept open); `cursor` is the last seeded date (`YYYY-MM-DD`), for a reader of the
// database;
// `updated_on` is the «today» of the call that wrote it (not the clock, so the database stays a
// function of its parameters).
pub const MIGRATIONS: &[Migration] = &[module_sdk_ledger::own::base_schema(
    "demo_e9_001",
    TABLES,
    "",
)];

/// A saved session.
#[derive(Debug, Clone)]
pub struct Saved {
    pub org: Id,
    pub template: String,
    pub gen_version: u32,
    pub state: DemoState,
}

/// Writes the session of `demo` (insert or replace).
pub fn save(demo: &mut Demo<'_, '_>) -> Result<()> {
    let state = demo.state();
    let text = serde_json::to_string(&state)?;
    let cursor = state.cursor.done_through().format("%Y-%m-%d").to_string();
    let today = demo.ctx.today().format("%Y-%m-%d").to_string();
    let (org, volume) = (demo.org.to_string(), demo.volume().code().to_string());
    let version = GEN_VERSION.to_string();
    // This is the module's service state (tier `sys`): it is not an input of the books and gets no
    // mark.
    demo.ctx.write_rows(SESSIONS, None, ChangeFrom::Start, |own| {
        own.execute(
            "INSERT INTO sys_demo_sessions (org_id, template, volume, gen_version, cursor, state, updated_on)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(org_id) DO UPDATE SET template = excluded.template,
               volume = excluded.volume, gen_version = excluded.gen_version,
               cursor = excluded.cursor, state = excluded.state, updated_on = excluded.updated_on",
            own::params![org, demo.template, volume, version, cursor, text, today],
        )
    })?;
    Ok(())
}

/// The saved sessions of the database, by organization.
pub fn load(ctx: &ReadCtx<'_>) -> Result<Vec<Saved>> {
    let rows = ctx.own_tables().rows(
        "SELECT org_id, template, gen_version, state FROM sys_demo_sessions ORDER BY org_id",
        own::params![],
        |r| {
            Ok((
                r.get::<String>(0)?,
                r.get::<String>(1)?,
                r.get::<i64>(2)?,
                r.get::<String>(3)?,
            ))
        },
    )?;
    let mut out = Vec::new();
    for (org, template, version, state) in rows {
        let org = Id::parse(&org).map_err(|_| {
            Error::internal(format!("sys_demo_sessions: некоректна організація {org}"))
        })?;
        let state: DemoState = serde_json::from_str(&state).map_err(|e| {
            Error::internal(format!("sys_demo_sessions: стан сеансу не прочитано: {e}"))
        })?;
        out.push(Saved {
            org,
            template,
            // saturate: a version beyond u32 does not exist: the generator counts from 1
            gen_version: u32::try_from(version).unwrap_or(0),
            state,
        });
    }
    Ok(out)
}

/// Returns the session of the first seeded organization in the database (by `org_id`). The server
/// reads it to continue a volume database and to describe its demo image (`server::demo_image`).
/// The server reaches it through the extension point [`module_sdk_ledger::demo::DemoSessions`] of
/// this module, which owns the table, not through its own SQL on the table. `None` if the database
/// has no row (it was not seeded with a volume).
pub fn first(ctx: &ReadCtx<'_>) -> Result<Option<DemoState>> {
    let Some(text) = ctx.own_tables().first(
        "SELECT state FROM sys_demo_sessions ORDER BY org_id LIMIT 1",
        own::params![],
        |r| r.get::<String>(0),
    )?
    else {
        return Ok(None);
    };
    let state: DemoState = serde_json::from_str(&text).map_err(|e| {
        Error::internal(format!("sys_demo_sessions: стан сеансу не прочитано: {e}"))
    })?;
    Ok(Some(state))
}

/// Returns the template of the first seeded organization in the database (by `org_id`), from the
/// same row as [`first`]; `None` if the database has no row.
pub fn first_template(ctx: &ReadCtx<'_>) -> Result<Option<String>> {
    ctx.own_tables().first(
        "SELECT template FROM sys_demo_sessions ORDER BY org_id LIMIT 1",
        own::params![],
        |r| r.get(0),
    )
}

/// The module's contribution to [`module_sdk_ledger::demo::DemoSessions`].
pub(crate) struct Sessions;

impl module_sdk_ledger::demo::DemoSessions for Sessions {
    fn first(&self, ctx: &ReadCtx<'_>) -> Result<Option<DemoState>> {
        first(ctx)
    }

    fn template(&self, ctx: &ReadCtx<'_>) -> Result<Option<String>> {
        first_template(ctx)
    }
}

/// The module's tables: every table that its migrations create.
pub const TABLES: &[module_sdk_ledger::own::Table] = &[SESSIONS];
/// A table of the module `demo`.
pub const SESSIONS: module_sdk_ledger::own::Table = module_sdk_ledger::table! {
    tier: System, owner: demo, entity: sessions,
    columns: {
        org_id: Text [pk],
        template: Text,
        volume: Text,
        gen_version: Integer,
        cursor: Text,
        state: Text,
        updated_on: Text,
    },
};
