//! The module's own tables of the financial statements:
//!
//! * `pri_statements_runs` — approved statements (snapshots, `StatementRun`): exact and presented
//!   values of every form of the set, the editions and the ledger fingerprint of the period; status
//!   `APPROVED` → `FILED`; a later approval supersedes an earlier one. A snapshot whose period was
//!   changed or reopened after the approval is shown as `STALE`;
//! * `pri_statements_comparatives` — comparative figures entered by hand or imported from the XML
//!   of the statements filed by another program (for enterprises without history in the system);
//! * `pri_statements_adjustments` — manual ±1 corrections of the rounding, with a reason;
//! * `pri_statements_manual_lines` — the values of the lines entered by hand, with a reason (line
//!   2310 of form 2-мс);
//! * `pri_statements_categories` — register `org_category`: the category of the enterprise by year;
//! * `pri_statements_share_events` and `pri_statements_share_settings` — register
//!   `share_capital_events` and the inputs of section IV of form 2 (joint-stock companies).

use std::collections::BTreeMap;

use module_sdk_ledger::codes::CodeEnum;
use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::own;
use module_sdk_ledger::prelude::*;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::domain::category::{Category, EurRate};
use crate::domain::eps::ShareEvent;
use crate::queries::run::Thousands;

/// The moment of a change by the clock of the application (a test can stop it).
fn now(app: &module_sdk_ledger::App) -> String {
    app.stamp().to_string()
}

// ---- comparatives ---------------------------------------------------------------------------

/// The column of a comparative (`pri_statements_comparatives.column_key`): `begin` — the
/// balance sheet on 31.12 of the previous year, `previous` — the same period of the previous
/// year.
#[derive(Debug, Clone, Copy, PartialEq, Eq, module_sdk_ledger::CodeEnum)]
pub enum ComparativeColumn {
    #[value(code = "begin")]
    Begin,
    #[value(code = "previous")]
    Previous,
}

/// Where a comparative comes from (`pri_statements_comparatives.source`; the same code in JSON).
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    module_sdk_ledger::CodeEnum,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schemars(rename = "StatementsComparativeSource")]
pub enum ComparativeSource {
    /// Entered by the accountant (`statements.comparatives.set`).
    #[value(code = "MANUAL")]
    Manual,
    /// Imported from the filed XML of the previous year.
    #[value(code = "IMPORT")]
    Import,
}

/// A comparative figure: exact (kopecks) and/or presented (units of the form, `"42.0"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[schemars(rename = "StatementsComparative")]
#[serde(rename_all = "camelCase")]
pub struct Comparative {
    pub form: String,
    pub edition: String,
    pub year: i32,
    /// The month in which the period of the statements ends (3, 6, 9, 12); 0 for the balance sheet
    /// at the beginning of the year (the same for every period of the year).
    pub month: u32,
    pub column: String,
    pub line: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact: Option<Amount>,
    /// Thousands of hryvnias as filed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presented: Option<Thousands>,
    pub source: ComparativeSource,
    #[serde(default)]
    pub comment: String,
}

impl Comparative {
    /// The figure in hryvnias: the exact one, or the thousands of the filed statement.
    pub fn amount(&self) -> Result<Amount> {
        self.exact
            .or_else(|| self.presented.map(|p| p.hryvnias().round(Rounding::Kopeck)))
            // `comparatives_set` refuses a line with neither: without both the row is damaged.
            .ok_or_else(|| {
                Error::internal(format!(
                    "порівняльний показник рядка {} форми № {} без значення",
                    self.line, self.form
                ))
            })
    }
}

/// The comparatives of an organization for a year (and a form), by their key (a bounded read).
pub fn comparatives(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    form: Option<&str>,
    year: i32,
) -> Result<Vec<Comparative>> {
    read_comparatives(ctx, org, form, year)
}

/// The comparatives of every form of `year`, for a port reader (the provider of `PriorYear`,
/// [`crate::ports::prior_year`]).
pub fn comparatives_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    year: i32,
) -> Result<Vec<Comparative>> {
    read_comparatives(ctx, org, None, year)
}

fn read_comparatives(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    form: Option<&str>,
    year: i32,
) -> Result<Vec<Comparative>> {
    // The rows of the organization (`own_tables_of`): a remembered read is of its organization.
    ctx.own_tables_of(org).rows(
        "SELECT form, edition, year, month, column_key, line, exact, presented, source, comment
         FROM pri_statements_comparatives
         WHERE org_id = :org AND year = :year AND (:form IS NULL OR form = :form)
         ORDER BY form, month, column_key, line",
        &[(":year", &year), (":form", &form)],
        |r| {
            Ok(Comparative {
                form: r.get(0)?,
                edition: r.get(1)?,
                year: r.get(2)?,
                month: r.get(3)?,
                column: r.get(4)?,
                line: r.get(5)?,
                exact: r.get(6)?,
                presented: r
                    .get::<Option<String>>(7)?
                    .map(|s| stored_thousands(&s))
                    .transpose()?,
                source: r.code(8)?,
                comment: r.get(9)?,
            })
        },
    )
}

/// The date from which a row of the statements of `year` changes them (`WriteCtx::write_rows`): the
/// statements of a year are cumulative from its 1 January.
fn year_from(year: i32) -> Result<ChangeFrom> {
    let first = Period::new(year, 1).map_err(|e| Error::field("year", e.to_string()))?;
    Ok(ChangeFrom::Date(first.first_day()))
}

/// A presented comparative that the store keeps as text (written from a decimal number). Text that
/// is not a number means a damaged row, which is a read error, not a missing value.
fn stored_thousands(s: &str) -> Result<Thousands> {
    s.parse::<Decimal>().map(Thousands::as_filed).map_err(|_| {
        Error::internal("пошкоджений рядок порівняльних показників: подане значення — не число")
    })
}

/// The place of a set of comparatives: a column of a form (in an edition) for a period.
pub struct ComparativesKey<'a> {
    pub form: &'a str,
    pub edition: &'a str,
    pub year: i32,
    pub month: u32,
    pub column: &'a str,
}

/// Replaces the comparatives of a form, year, month and column with `lines`, each of its own
/// edition.
pub fn set_comparatives(
    ctx: &mut WriteCtx<'_>,
    org: &Id,
    key: &ComparativesKey<'_>,
    lines: &[Comparative],
) -> Result<()> {
    let at_now = now(ctx.app());
    let ComparativesKey {
        form,
        edition: _,
        year,
        month,
        column,
    } = *key;
    ctx.write_rows(crate::model::schema::COMPARATIVES, Some(org), year_from(year)?, |table| {
        table.execute(
            "DELETE FROM pri_statements_comparatives
             WHERE org_id = ?1 AND form = ?2 AND year = ?3 AND month = ?4 AND column_key = ?5",
            own::params![org, form, year, month, column],
        )?;
        let at = at_now;
        for c in lines {
            if c.exact.is_none() && c.presented.is_none() {
                continue;
            }
            table.execute(
                "INSERT INTO pri_statements_comparatives
                 (org_id, form, edition, year, month, column_key, line, exact, presented, source, comment, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                own::params![
                    org,
                    form,
                    c.edition,
                    year,
                    month,
                    column,
                    c.line,
                    c.exact,
                    c.presented.map(|d| d.decimal().normalize().to_string()),
                    c.source.code(),
                    c.comment,
                    at
                ],
            )?;
        }
        Ok(())
    })?;
    ctx.notify(crate::StatementsEntity::Statements, org, "CHANGED");
    Ok(())
}

// ---- rounding adjustments -------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[schemars(rename = "StatementsAdjustment")]
#[serde(rename_all = "camelCase")]
pub struct Adjustment {
    pub form: String,
    pub year: i32,
    pub month: u32,
    pub column: String,
    pub line: String,
    pub delta: i64,
    pub reason: String,
}

/// The rounding corrections of a form for a period, by their key (a bounded read).
pub fn adjustments(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    form: &str,
    year: i32,
    month: u32,
) -> Result<Vec<Adjustment>> {
    ctx.own_tables().rows(
        "SELECT form, year, month, column_key, line, delta, reason FROM pri_statements_adjustments
         WHERE org_id = ?1 AND form = ?2 AND year = ?3 AND month = ?4 ORDER BY column_key, line",
        own::params![org, form, year, month],
        |r| {
            Ok(Adjustment {
                form: r.get(0)?,
                year: r.get(1)?,
                month: r.get(2)?,
                column: r.get(3)?,
                line: r.get(4)?,
                delta: r.get(5)?,
                reason: r.get(6)?,
            })
        },
    )
}

/// Sets (`delta` ±1) or removes (`delta` 0) a manual correction of the rounding.
pub fn set_adjustment(ctx: &mut WriteCtx<'_>, org: &Id, a: &Adjustment) -> Result<()> {
    let at_now = now(ctx.app());
    ctx.write_rows(
        crate::model::schema::ADJUSTMENTS,
        Some(org),
        year_from(a.year)?,
        |table| {
            table.execute(
            "DELETE FROM pri_statements_adjustments WHERE org_id = ?1 AND form = ?2 AND year = ?3
             AND month = ?4 AND column_key = ?5 AND line = ?6",
            own::params![org, a.form, a.year, a.month, a.column, a.line],
        )?;
            if a.delta != 0 {
                table.execute(
                    "INSERT INTO pri_statements_adjustments
                 (org_id, form, year, month, column_key, line, delta, reason, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    own::params![
                        org,
                        a.form,
                        a.year,
                        a.month,
                        a.column,
                        a.line,
                        a.delta,
                        a.reason,
                        at_now.clone()
                    ],
                )?;
            }
            Ok(())
        },
    )?;
    ctx.notify(crate::StatementsEntity::Statements, org, "CHANGED");
    Ok(())
}

// ---- manual lines ---------------------------------------------------------------------------

/// The value of a line entered by hand (a line of its edition with `manual: true`): the exact
/// amount in hryvnias for the period of the statements ending in `year`, `month` (cumulative from 1
/// January), with the reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[schemars(rename = "StatementsManualLine")]
#[serde(rename_all = "camelCase")]
pub struct ManualLine {
    pub form: String,
    pub year: i32,
    pub month: u32,
    pub line: String,
    pub amount: Amount,
    pub reason: String,
}

/// The lines of a form entered by hand for a period, by their key (a bounded read).
pub fn manual_lines(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    form: &str,
    year: i32,
    month: u32,
) -> Result<Vec<ManualLine>> {
    ctx.own_tables().rows(
        "SELECT form, year, month, line, amount, reason FROM pri_statements_manual_lines
         WHERE org_id = ?1 AND form = ?2 AND year = ?3 AND month = ?4 ORDER BY line",
        own::params![org, form, year, month],
        |r| {
            Ok(ManualLine {
                form: r.get(0)?,
                year: r.get(1)?,
                month: r.get(2)?,
                line: r.get(3)?,
                amount: r.get(4)?,
                reason: r.get(5)?,
            })
        },
    )
}

/// Sets (a non-zero amount) or removes (zero) the value of a line entered by hand.
pub fn set_manual_line(ctx: &mut WriteCtx<'_>, org: &Id, m: &ManualLine) -> Result<()> {
    let at_now = now(ctx.app());
    ctx.write_rows(
        crate::model::schema::MANUAL_LINES,
        Some(org),
        year_from(m.year)?,
        |table| {
            table.execute(
            "DELETE FROM pri_statements_manual_lines WHERE org_id = ?1 AND form = ?2 AND year = ?3
             AND month = ?4 AND line = ?5",
            own::params![org, m.form, m.year, m.month, m.line],
        )?;
            if !m.amount.is_zero() {
                table.execute(
                    "INSERT INTO pri_statements_manual_lines
                 (org_id, form, year, month, line, amount, reason, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    own::params![
                        org,
                        m.form,
                        m.year,
                        m.month,
                        m.line,
                        m.amount,
                        m.reason,
                        at_now.clone()
                    ],
                )?;
            }
            Ok(())
        },
    )?;
    ctx.notify(crate::StatementsEntity::Statements, org, "CHANGED");
    Ok(())
}

// ---- category -------------------------------------------------------------------------------

/// A record of the register `org_category`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[schemars(rename = "StatementsCategoryRecord")]
#[serde(rename_all = "camelCase")]
pub struct CategoryRecord {
    pub year: i32,
    pub category: Category,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub computed: Option<Category>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assets: Option<Amount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revenue: Option<Amount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub employees: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<EurRate>,
    pub source: CategorySource,
    pub reason: String,
}

/// How the category of a year was set (`pri_statements_categories.source`; the same code in JSON).
#[derive(Debug, Clone, Copy, PartialEq, Eq, module_sdk_ledger::CodeEnum)]
pub enum CategorySource {
    /// The category computed from the indicators.
    #[value(code = "AUTO", label = "Розраховано за показниками")]
    Auto,
    /// Chosen by the accountant, with a reason.
    #[value(code = "MANUAL", label = "Вручну")]
    Manual,
}

module_sdk_ledger::labelled_codes!(CategorySource, "StatementsCategorySource");

pub fn category_record(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    year: i32,
) -> Result<Option<CategoryRecord>> {
    // The rows of the organization (`own_tables_of`): a remembered read is of its organization.
    ctx.own_tables_of(org).first(
        "SELECT year, category, computed, assets, revenue, employees, rate, source, reason
             FROM pri_statements_categories WHERE org_id = :org AND year = :year",
        &[(":year", &year)],
        |r| {
            let computed: Option<String> = r.get(2)?;
            let rate: Option<String> = r.get(6)?;
            Ok(CategoryRecord {
                year: r.get(0)?,
                category: stored_category(&r.get::<String>(1)?)?,
                computed: computed.as_deref().map(stored_category).transpose()?,
                assets: r.get(3)?,
                revenue: r.get(4)?,
                employees: r.get(5)?,
                rate: rate.map(|s| stored_rate(&s, year)).transpose()?,
                source: r.code(7)?,
                reason: r.get(8)?,
            })
        },
    )
}

/// The rate of the euro of the category of `year`, stored as text.
fn stored_rate(s: &str, year: i32) -> Result<EurRate> {
    s.parse::<Decimal>().map(EurRate::new).map_err(|_| {
        Error::internal(format!(
            "курс категорії підприємства за {year} рік у базі — «{s}», а не число"
        ))
    })
}

/// A category the store keeps (written by [`set_category_record`] from [`Category::code`]); any
/// other text is a damaged record, not «no record».
fn stored_category(code: &str) -> Result<Category> {
    Category::parse(code.trim())
        .ok_or_else(|| Error::internal(format!("категорія підприємства в базі — «{code}»")))
}

pub fn set_category_record(ctx: &mut WriteCtx<'_>, org: &Id, c: &CategoryRecord) -> Result<()> {
    let at_now = now(ctx.app());
    ctx.write_rows(crate::model::schema::CATEGORIES, Some(org), year_from(c.year)?, |table| {
        table.execute(
            "INSERT INTO pri_statements_categories
             (org_id, year, category, computed, assets, revenue, employees, rate, source, reason, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT (org_id, year) DO UPDATE SET category = excluded.category,
               computed = excluded.computed, assets = excluded.assets, revenue = excluded.revenue,
               employees = excluded.employees, rate = excluded.rate, source = excluded.source,
               reason = excluded.reason, updated_at = excluded.updated_at",
            own::params![
                org,
                c.year,
                c.category.code(),
                c.computed.map(Category::code),
                c.assets,
                c.revenue,
                c.employees,
                c.rate.map(|d| d.to_string()),
                c.source.code(),
                c.reason,
                at_now.clone()
            ],
        )?;
        Ok(())
    })?;
    ctx.notify(crate::StatementsEntity::Statements, org, "CHANGED");
    Ok(())
}

// ---- shares ---------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[schemars(rename = "StatementsShareEventRow")]
#[serde(rename_all = "camelCase")]
pub struct ShareEventRow {
    #[serde(flatten)]
    pub event: ShareEvent,
    pub note: String,
}

/// The share capital events of an organization, by its key (a bounded read).
pub fn share_events(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
) -> Result<Vec<ShareEventRow>> {
    ctx.own_tables().rows(
        "SELECT date, kind, qty, note FROM pri_statements_share_events WHERE org_id = ?1
         ORDER BY date, line_no",
        own::params![org],
        |r| {
            Ok(ShareEventRow {
                event: ShareEvent {
                    date: r.get(0)?,
                    kind: r.code(1)?,
                    qty: r.get(2)?,
                },
                note: r.get(3)?,
            })
        },
    )
}

pub fn set_share_events(ctx: &mut WriteCtx<'_>, org: &Id, events: &[ShareEventRow]) -> Result<()> {
    ctx.write_rows(
        crate::model::schema::SHARE_EVENTS,
        Some(org),
        ChangeFrom::Start,
        |table| {
            table.execute(
                "DELETE FROM pri_statements_share_events WHERE org_id = ?1",
                own::params![org],
            )?;
            for (line_no, e) in (1_i64..).zip(events) {
                table.execute(
                "INSERT INTO pri_statements_share_events (org_id, line_no, date, kind, qty, note)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                own::params![
                    org,
                    line_no,
                    e.event.date,
                    e.event.kind.code(),
                    e.event.qty,
                    e.note
                ],
            )?;
            }
            Ok(())
        },
    )?;
    ctx.notify(crate::StatementsEntity::Statements, org, "CHANGED");
    Ok(())
}

/// Potential ordinary shares and dividends on preferred shares of a year (П(С)БО 24).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, schemars::JsonSchema)]
#[schemars(rename = "StatementsShareSettings")]
#[serde(rename_all = "camelCase")]
pub struct ShareSettings {
    pub potential: i64,
    pub preferred: Amount,
}

pub fn share_settings(ctx: &ReadCtx<'_>, org: &Id, year: i32) -> Result<ShareSettings> {
    Ok(ctx
        .own_tables()
        .first(
            "SELECT potential, preferred FROM pri_statements_share_settings WHERE org_id = ?1 AND year = ?2",
            own::params![org, year],
            |r| {
                Ok(ShareSettings {
                    potential: r.get(0)?,
                    preferred: r.get(1)?,
                })
            },
        )?
        // saturate: without share settings for the year, use the defaults (no potential shares)
        .unwrap_or_default())
}

pub fn set_share_settings(
    ctx: &mut WriteCtx<'_>,
    org: &Id,
    year: i32,
    s: ShareSettings,
) -> Result<()> {
    ctx.write_rows(
        crate::model::schema::SHARE_SETTINGS,
        Some(org),
        year_from(year)?,
        |table| {
            table.execute(
                "INSERT INTO pri_statements_share_settings (org_id, year, potential, preferred)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (org_id, year) DO UPDATE SET potential = excluded.potential,
               preferred = excluded.preferred",
                own::params![org, year, s.potential, s.preferred],
            )?;
            Ok(())
        },
    )?;
    Ok(())
}

// ---- snapshots ------------------------------------------------------------------------------

/// A stored snapshot of approved statements.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
#[schemars(rename = "StatementsStoredRun")]
#[serde(rename_all = "camelCase")]
pub struct StoredRun {
    pub id: Id,
    pub period_type: u8,
    pub period_month: u32,
    pub period_year: i32,
    pub framework: String,
    pub status: RunStatus,
    pub fingerprint: String,
    pub data: Value,
    pub reason: String,
    pub created_at: String,
}

/// The status of a stored snapshot of the statements (`pri_statements_runs.status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, module_sdk_ledger::CodeEnum)]
pub enum RunStatus {
    #[value(code = "APPROVED", label = "Затверджено")]
    Approved,
    #[value(code = "FILED", label = "Подано")]
    Filed,
    /// An approved snapshot a later one of the same period replaced.
    #[value(code = "SUPERSEDED", label = "Замінено пізнішим затвердженням")]
    Superseded,
}

module_sdk_ledger::labelled_codes!(RunStatus, "StatementsStoredRunStatus");

fn run_of(r: &own::Row<'_>) -> Result<StoredRun> {
    let data: String = r.get(7)?;
    Ok(StoredRun {
        id: r.get(0)?,
        period_type: r.get(1)?,
        period_month: r.get(2)?,
        period_year: r.get(3)?,
        framework: r.get(4)?,
        status: r.code(5)?,
        fingerprint: r.get(6)?,
        data: serde_json::from_str(&data)?,
        reason: r.get(8)?,
        created_at: r.get(9)?,
    })
}

const RUN_COLUMNS: &str = "id, period_type, period_month, period_year, framework, status, fingerprint, data, reason, created_at";

pub fn runs(ctx: &dyn PostingReads, org: &Id, year: Option<i32>) -> Result<Vec<StoredRun>> {
    // The rows of the organization (`own_tables_of`): a remembered read is of its organization.
    ctx.own_tables_of(org).rows(
        &format!(
            "SELECT {RUN_COLUMNS} FROM pri_statements_runs
          WHERE org_id = :org AND (:year IS NULL OR period_year = :year)
         ORDER BY period_year DESC, period_month DESC, created_at DESC"
        ),
        &[(":year", &year)],
        run_of,
    )
}

/// A stored snapshot and its organization, by its id (a bounded read).
pub fn run(ctx: &dyn module_sdk_ledger::BoundedReads, id: &Id) -> Result<Option<(Id, StoredRun)>> {
    ctx.own_tables().first(
        &format!("SELECT {RUN_COLUMNS}, org_id FROM pri_statements_runs WHERE id = ?1"),
        own::params![id],
        |r| Ok((r.get(10)?, run_of(r)?)),
    )
}

/// The latest approved or filed snapshot of a period.
pub fn current_run(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: module_sdk_ledger::kernel::TaxPeriod,
) -> Result<Option<StoredRun>> {
    let (period_type, month, year) = (
        period.kind().code(),
        period.end().month(),
        period.end().year(),
    );
    ctx.own_tables().first(
        &format!(
            "SELECT {RUN_COLUMNS} FROM pri_statements_runs WHERE org_id = ?1 AND period_type = ?2
         AND period_month = ?3 AND period_year = ?4 AND status IN (?5, ?6)
         ORDER BY created_at DESC LIMIT 1"
        ),
        own::params![
            org,
            period_type,
            month,
            year,
            RunStatus::Approved.sql(),
            RunStatus::Filed.sql()
        ],
        run_of,
    )
}

/// Stores a new snapshot; earlier approved ones of the same period become `SUPERSEDED`.
pub fn insert_run(ctx: &mut WriteCtx<'_>, org: &Id, run: &StoredRun) -> Result<()> {
    ctx.write_rows(crate::model::schema::RUNS, Some(org), year_from(run.period_year)?, |table| {
        table.execute(
            "UPDATE pri_statements_runs SET status = ?5 WHERE org_id = ?1 AND period_type = ?2
             AND period_month = ?3 AND period_year = ?4 AND status = ?6",
            own::params![
                org,
                run.period_type,
                run.period_month,
                run.period_year,
                RunStatus::Superseded.sql(),
                RunStatus::Approved.sql()
            ],
        )?;
        table.execute(
            "INSERT INTO pri_statements_runs
             (id, org_id, period_type, period_month, period_year, framework, status, fingerprint, data, reason, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            own::params![
                run.id,
                org,
                run.period_type,
                run.period_month,
                run.period_year,
                run.framework,
                run.status.code(),
                run.fingerprint,
                run.data.to_string(),
                run.reason,
                run.created_at
            ],
        )?;
        Ok(())
    })?;
    ctx.notify(crate::StatementsEntity::Statements, org, "CHANGED");
    Ok(())
}

pub fn set_run_status(ctx: &mut WriteCtx<'_>, id: &Id, status: &str) -> Result<()> {
    let Some((org, stored)) = run(ctx, id)? else {
        return Ok(());
    };
    ctx.write_rows(
        crate::model::schema::RUNS,
        Some(&org),
        year_from(stored.period_year)?,
        |table| {
            table.execute(
                "UPDATE pri_statements_runs SET status = ?2 WHERE id = ?1",
                own::params![id, status],
            )?;
            Ok(())
        },
    )?;
    Ok(())
}

/// Presented units of a form by column key and line code.
pub type PresentedColumns = BTreeMap<String, BTreeMap<String, i64>>;

/// Lines of a form of a stored snapshot: column key → line → presented units.
pub fn snapshot_presented(run: &StoredRun, form: &str) -> Option<(String, PresentedColumns)> {
    let f = run
        .data
        .get("forms")?
        .as_array()?
        .iter()
        .find(|f| f.get("form").and_then(Value::as_str) == Some(form))?;
    let edition = f.get("edition")?.as_str()?.to_string();
    let mut out: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
    for (col, lines) in f.get("presented")?.as_object()? {
        let m = lines
            .as_object()?
            .iter()
            .filter_map(|(l, v)| v.as_i64().map(|x| (l.clone(), x)))
            .collect();
        out.insert(col.clone(), m);
    }
    Some((edition, out))
}

pub fn run_created_now(app: &module_sdk_ledger::App) -> String {
    now(app)
}
