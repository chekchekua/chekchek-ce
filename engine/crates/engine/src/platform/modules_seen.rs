//! The modules a database has seen, and those of them that a build lacks (the mode «модуль
//! відсутній»): the portability of a database between builds with different sets of modules.
//!
//! * **What a database knows.** Every opening that brings a database up to its build writes the
//!   modules of the build into `sys_core_modules` ([`record`]): code, tier ([`crate::ModuleTier`])
//!   and label. A module the build lacks keeps its row, so the database knows the tier of every
//!   module it has seen. The same opening writes the version of every module into
//!   `sys_core_module_versions`: the authors of the ledger rows
//!   ([`crate::platform::ledger::writer::author`]).
//! * **The owner of a migration** is read from its id, `<owner>_e<epoch>_<NNN>`
//!   (`store::migration_owner`; the build enforces the rule for every module migration, D03 for
//!   tables).
//! * **A module absent from the build** ([`absent`]): the database has its row, and the build has no
//!   module with that code. Its applied migrations are kept ([`Opening::kept`]): the database opens,
//!   no migration, seeder or rebuild runs over its tables, and its rows stay as they are. Any other
//!   migration the build does not know (from the core or a module in the build) means a newer schema
//!   (`store::Error::NewerSchema`). A program older than the database is refused by its release
//!   (`store::Error::NewerRelease`), so a module that a later release added is not taken for an
//!   absent one.
//! * **Its data** (the cards, documents and records that the shared tables of the core keep under
//!   the codes of its types) is read-only: a type that no module of the build declares is read from
//!   what is stored, and every write of it is rejected ([`refusal`]), naming the module and its
//!   version. In a build with the module again, everything is as it was.
//! * **Its place in the books.** An over-ledger module never writes the books (no entries, movements
//!   of core registers or closing step), so they do not depend on it. The rows of a regulated module
//!   stay in the books and in the reports of the core. They are never deleted or replaced
//!   (`WriteCtx::guard_absent_authors`), and a month with them is neither closed nor reopened
//!   (`ReadCtx::absent_author_of_month`): the closing would leave out the steps of the module.
//! * **Its codes.** The objects of a module live in the namespace of its code (`proj.plan`), and a
//!   regulated module may have a second one (`hr` of `payroll`). The database does not record the
//!   second, so [`absent`] reads it from the authorship of the documents: a version of a document is
//!   written by the module of its type.
//! * **Its fields in the cards and documents of others** (an extension of the organization card) are
//!   not fields of this build. A save keeps them as they are stored
//!   (`crate::meta::unknown_keys::keep_document_keys`, `keep_catalog_keys`), and the policy keeps its
//!   sections (`AccountingPolicy::with_unknown_of`).

use rusqlite::Connection;
use serde::Serialize;

use crate::app::App;
use crate::error::{Error, Result};
use crate::platform::manifest::ModuleTier;
use crate::platform::storage::tables::MODULES;
use crate::platform::write_guard::platform_write;

pub(crate) mod signal;

/// The stored value of [`ModuleTier::Ledger`].
pub const LEDGER: &str = "LEDGER";

/// The stored value of [`ModuleTier::Extension`].
pub const EXTENSION: &str = "EXTENSION";

/// The stored value of a tier.
pub fn tier_value(tier: ModuleTier) -> &'static str {
    match tier {
        ModuleTier::Ledger => LEDGER,
        ModuleTier::Extension => EXTENSION,
    }
}

/// A module that the database has seen and the build lacks (`system.info.get` → `absentModules`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AbsentModule {
    pub code: String,
    pub label: String,
    /// The version the database was last opened with; `None` for a database that recorded the
    /// module before it recorded versions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// What the user reads: «Модуль «…» версії … не підключено: його дані лише для читання».
    pub notice: String,
    #[serde(skip)]
    tier: ModuleTier,
    /// The namespaces of its codes: its own code and any other that its documents are in.
    #[serde(skip)]
    spaces: Vec<String>,
}

impl AbsentModule {
    fn new(row: SeenModule) -> Self {
        let SeenModule {
            code,
            tier,
            label,
            version,
        } = row;
        let named = named(&label, version.as_deref());
        let notice = match tier {
            ModuleTier::Ledger => format!(
                "Модуль {named} не підключено в цій збірці програми: його дані лише для читання, а проводки й рухи лишаються в обліку"
            ),
            ModuleTier::Extension => format!(
                "Модуль {named} не підключено в цій збірці програми: його дані лише для читання"
            ),
        };
        AbsentModule {
            spaces: vec![code.clone()],
            code,
            label,
            version,
            notice,
            tier,
        }
    }

    /// «Зарплата і кадри» версії 0.24.0.
    pub(crate) fn named(&self) -> String {
        named(&self.label, self.version.as_deref())
    }

    /// Whether the type, register or step `code` is in a namespace of the module.
    pub(crate) fn owns(&self, code: &str) -> bool {
        code.split_once('.')
            .is_some_and(|(space, _)| self.spaces.iter().any(|s| s == space))
    }
}

/// A module as a message names it: its label with its version.
fn named(label: &str, version: Option<&str>) -> String {
    match version {
        Some(v) => format!("«{label}» версії {v}"),
        None => format!("«{label}»"),
    }
}

/// A module the database has seen.
struct SeenModule {
    code: String,
    tier: ModuleTier,
    label: String,
    version: Option<String>,
}

/// The modules the database has seen, ordered by code, each with the version it was last opened
/// with; empty for a database without the table (one created in the window of epoch 9 before the
/// table existed).
fn seen(conn: &Connection) -> Result<Vec<SeenModule>> {
    if !store::table_exists(conn, MODULES)? {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare_cached(
        "SELECT m.code, m.tier, m.label,
                (SELECT v.version FROM sys_core_module_versions v
                  WHERE v.code = m.code ORDER BY v.id DESC LIMIT 1)
           FROM sys_core_modules m ORDER BY m.code",
    )?;
    let rows = stmt.query_map([], |r| {
        let tier: String = r.get(1)?;
        Ok(SeenModule {
            code: r.get(0)?,
            tier: if tier == EXTENSION {
                ModuleTier::Extension
            } else {
                ModuleTier::Ledger
            },
            label: r.get(2)?,
            version: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Writes the modules of the build into the database (in the opening transaction): a new one with
/// the time it is first seen, a known one with its current tier and label. Modules that the build
/// lacks keep their rows.
pub(crate) fn record(conn: &Connection, app: &App) -> Result<()> {
    platform_write(|| -> rusqlite::Result<()> {
        // A write statement is never cached (write_guard.rs): prepared and dropped here.
        let mut stmt = conn.prepare(
            "INSERT INTO sys_core_modules(code, tier, label) VALUES (?1, ?2, ?3)
             ON CONFLICT(code) DO UPDATE SET tier = excluded.tier, label = excluded.label
             WHERE tier <> excluded.tier OR label <> excluded.label",
        )?;
        for m in &app.manifests {
            stmt.execute([m.code, tier_value(m.tier), m.label])?;
        }
        // The version of every module in the build (for the authorship of a write,
        // `ledger::writer::author`): a version seen before keeps its row and id, so the rows it
        // wrote keep their author; a row is never changed.
        let mut stmt = conn.prepare(
            "INSERT INTO sys_core_module_versions(code, version, tier) VALUES (?1, ?2, ?3)
             ON CONFLICT(code, version) DO NOTHING",
        )?;
        for m in &app.manifests {
            stmt.execute([m.code, App::version_of(m), tier_value(m.tier)])?;
        }
        Ok(())
    })?;
    Ok(())
}

/// The modules the database has seen and `app` lacks, ordered by code. The common answer, none,
/// costs one read of a small table.
pub fn absent(conn: &Connection, app: &App) -> Result<Vec<AbsentModule>> {
    let mut absent: Vec<AbsentModule> = seen(conn)?
        .into_iter()
        .filter(|m| !app.has_module(&m.code))
        .map(AbsentModule::new)
        .collect();
    if absent.iter().any(|m| m.tier == ModuleTier::Ledger) {
        add_document_spaces(conn, app, &mut absent)?;
    }
    Ok(absent)
}

/// Whether [`absent`] has a module: what every save of a stored card or document asks.
pub(crate) fn any_absent(conn: &Connection, app: &App) -> Result<bool> {
    if !store::table_exists(conn, MODULES)? {
        return Ok(false);
    }
    let mut stmt = conn.prepare_cached("SELECT code FROM sys_core_modules")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        if !app.has_module(&r.get::<_, String>(0)?) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The regulated ones of [`absent`]: the modules whose rows and closing steps the books may hold.
pub(crate) fn absent_ledger(conn: &Connection, app: &App) -> Result<Vec<AbsentModule>> {
    let mut absent = absent(conn, app)?;
    absent.retain(|m| m.tier == ModuleTier::Ledger);
    Ok(absent)
}

/// Adds to the `absent` modules the namespaces of their documents that differ from their codes
/// (`hr.hire` of `payroll`), from the author of the versions of those documents.
fn add_document_spaces(conn: &Connection, app: &App, absent: &mut [AbsentModule]) -> Result<()> {
    for doc_type in document_types(conn)? {
        if app.document_meta(&doc_type).is_some() || absent.iter().any(|m| m.owns(&doc_type)) {
            continue;
        }
        let Some((space, _)) = doc_type.split_once('.') else {
            continue;
        };
        let Some(author) = author_of_type(conn, &doc_type)? else {
            continue;
        };
        if let Some(m) = absent.iter_mut().find(|m| m.code == author) {
            m.spaces.push(space.to_string());
        }
    }
    Ok(())
}

/// The types of the stored documents. Each step seeks the next type in the index of the types, so
/// the read costs the number of types, not of documents.
fn document_types(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(
        "WITH RECURSIVE types(type) AS (
           SELECT min(type) FROM pri_core_documents
           UNION ALL
           SELECT (SELECT min(d.type) FROM pri_core_documents d WHERE d.type > types.type)
             FROM types WHERE types.type IS NOT NULL
         )
         SELECT type FROM types WHERE type IS NOT NULL",
    )?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The module that wrote the documents of `doc_type` (one version of one of them names it).
fn author_of_type(conn: &Connection, doc_type: &str) -> Result<Option<String>> {
    use rusqlite::OptionalExtension;
    Ok(conn
        .prepare_cached(
            "SELECT v.code FROM pri_core_documents d
               JOIN pri_core_document_versions dv ON dv.doc_id = d.id
               JOIN sys_core_module_versions v ON v.id = dv.author
              WHERE d.type = ?1 LIMIT 1",
        )?
        .query_row([doc_type], |r| r.get(0))
        .optional()?)
}

/// The module of any tier (over-ledger, or from another edition, such as the report builder of the
/// Enterprise edition) that the database has seen, `app` lacks and that owns the namespace of
/// `code` (`report_builder.custom_report` belongs to `report_builder`): `(code, label)` from its
/// `sys_core_modules` row. `None` if the namespace belongs to a module in the build or to one the
/// database has never seen.
pub fn seen_owner_lacking(
    conn: &Connection,
    app: &App,
    code: &str,
) -> Result<Option<(String, String)>> {
    let Some((space, _)) = code.split_once('.') else {
        return Ok(None);
    };
    if app.has_module(space) {
        return Ok(None);
    }
    Ok(seen(conn)?
        .into_iter()
        .find(|m| m.code == space)
        .map(|m| (m.code, m.label)))
}

/// The message for a report that the build lacks but whose module the database has seen (a saved
/// report builder variant in a build without it): the report belongs to a module of another build,
/// and the saved variants stay in the database. `None` if the report is not from such a module. A
/// platform read for the read use cases (`report.run`) and the checks of saved variants, which pass
/// their read context rather than the connection.
pub fn report_of_lacking_module(
    ctx: &crate::ctx::ReadCtx<'_>,
    report: &str,
) -> Result<Option<String>> {
    let app = ctx.app();
    if app.report_meta(report).is_some() {
        return Ok(None);
    }
    Ok(seen_owner_lacking(ctx.conn(), app, report)?.map(|(_, label)| {
        format!(
            "Звіт належить модулю «{label}», якого немає в цій збірці програми. Збережені варіанти звіту лишаються в базі й відкриються в збірці з цим модулем"
        )
    }))
}

/// Whether the type, register or step code `code` is in a namespace of one of the `absent` modules
/// (`proj.plan` belongs to `proj`): the codes of a module are always `<namespace>.<code>`.
pub(crate) fn is_of_absent(absent: &[AbsentModule], code: &str) -> bool {
    absent.iter().any(|m| m.owns(code))
}

/// [`is_of_absent`] for an over-ledger module: the books never depend on such a code.
pub(crate) fn is_of_absent_extension(absent: &[AbsentModule], code: &str) -> bool {
    absent
        .iter()
        .any(|m| m.tier == ModuleTier::Extension && m.owns(code))
}

/// What an opening does with the migrations in a database that `app` does not know.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opening {
    /// Migrations of a module the build lacks: kept, and nothing runs over them.
    pub kept: Vec<String>,
    /// All others: the database is from a newer program (`store::Error::NewerSchema`).
    pub newer: Vec<String>,
}

/// The migrations applied to the database that `app` does not know, split by owner.
pub fn opening(conn: &Connection, app: &App) -> Result<Opening> {
    let unknown = store::unknown_migrations(conn, app.migrations())?;
    if unknown.is_empty() {
        return Ok(Opening::default());
    }
    let absent = absent(conn, app)?;
    let (kept, newer) = unknown.into_iter().partition(|id| {
        store::migration_owner(id).is_some_and(|owner| absent.iter().any(|a| a.code == owner))
    });
    Ok(Opening { kept, newer })
}

/// The module absent from `app` that owns type `code` (a type no module of the build declares): the
/// module of the code's namespace (`proj.project` belongs to `proj`), otherwise the only absent
/// module. `None` if no module is absent, or the namespace is of a module the build has (the type
/// was renamed, not taken off with its module).
pub fn owner_of_type(conn: &Connection, app: &App, code: &str) -> Result<Option<AbsentModule>> {
    let absent = absent(conn, app)?;
    if let Some(m) = absent.iter().find(|m| m.owns(code)) {
        return Ok(Some(m.clone()));
    }
    if code
        .split_once('.')
        .is_some_and(|(space, _)| app.has_module(space))
    {
        return Ok(None);
    }
    Ok(match absent.as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    })
}

/// The error that rejects a write of an object of type `code` from a module the build lacks; `None`
/// if the build declares the type or no absent module owns it.
pub fn refusal(conn: &Connection, app: &App, code: &str) -> Result<Option<Error>> {
    if app.catalog_meta(code).is_some() || app.document_meta(code).is_some() {
        return Ok(None);
    }
    Ok(owner_of_type(conn, app, code)?.map(|m| Error::business(refusal_text(&m))))
}

/// The text of [`refusal`].
fn refusal_text(m: &AbsentModule) -> String {
    let named = m.named();
    match m.tier {
        ModuleTier::Ledger => format!(
            "Модуль {named} не підключено в цій збірці програми: його документи й довідники лише для читання, провести документ чи скасувати його проведення не можна. Відкрийте базу збіркою з цим модулем"
        ),
        ModuleTier::Extension => format!(
            "Модуль {named} не підключено в цій збірці програми: його дані лише для читання. Щоб змінити їх, відкрийте базу збіркою з цим модулем"
        ),
    }
}

/// If `code` is a type of a module the build lacks, puts the warning «Модуль … не
/// підключено: його дані лише для читання» first among the `warnings` of the card or document
/// representation `v` (`doc.get`, `catalog.get`). For a type of the build, does nothing.
pub(crate) fn mark_read_only(
    conn: &Connection,
    app: &App,
    code: &str,
    v: &mut serde_json::Value,
) -> Result<()> {
    if app.catalog_meta(code).is_some() || app.document_meta(code).is_some() {
        return Ok(());
    }
    let Some(module) = owner_of_type(conn, app, code)? else {
        return Ok(());
    };
    let warning = serde_json::to_value(crate::error::FieldError::new("", module.notice))?;
    match v.get_mut("warnings") {
        Some(serde_json::Value::Array(w)) => w.insert(0, warning),
        // The representation omits `warnings` when there are none.
        _ => v["warnings"] = serde_json::Value::Array(vec![warning]),
    }
    Ok(())
}

/// Whether `code` is a card or document type of a module the build lacks (no module of
/// the build declares it): it is read from what is stored and never written.
pub(crate) fn is_absent_type(conn: &Connection, app: &App, code: &str) -> Result<bool> {
    if app.catalog_meta(code).is_some() || app.document_meta(code).is_some() {
        return Ok(false);
    }
    Ok(owner_of_type(conn, app, code)?.is_some())
}
