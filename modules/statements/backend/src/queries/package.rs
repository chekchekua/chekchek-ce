//! The set of statements of an enterprise for a period: the forms of its reporting framework
//! (micro: 1-мс, 2-мс; small: 1-м, 2-м; full: 1, 2 and, for the year, 3 or 3-н by the accounting
//! policy, 4, 5), the control relations between the forms, and the approval with a snapshot.

mod controls;

use std::rc::Rc;

use chrono::{Datelike, NaiveDate};
use module_sdk_ledger::core_catalogs::OrganizationData;
use module_sdk_ledger::fields::value;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::domain::category::Category;
use crate::model::edition::{ControlSeverity, Framework};
use crate::model::policy::CashFlowMethod;
use crate::queries::run::{Builder, ColumnSource, FormRun, StatementPeriod, tax_period_of};
use crate::queries::store::{self, StoredRun};
use module_sdk_ledger::closing::{MonthStatus, status};
use module_sdk_ledger::notice::Notice;

use crate::rules::notices::StatementsNotice as N;

/// The forms of a framework for a period ending `to` (the cash flow, equity and notes forms are
/// annual).
pub fn forms_of(framework: Framework, to: NaiveDate, method: CashFlowMethod) -> Vec<&'static str> {
    let annual = to.month() == 12 && to.day() == 31;
    match framework {
        Framework::Micro => vec!["1-мс", "2-мс"],
        Framework::Small => vec!["1-м", "2-м"],
        Framework::Full if annual => vec![
            "1",
            "2",
            match method {
                CashFlowMethod::Direct => "3",
                CashFlowMethod::Indirect => "3-н",
            },
            "4",
            "5",
        ],
        Framework::Full => vec!["1", "2"],
    }
}

/// A control relation between the forms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[schemars(rename = "StatementsCrossControl")]
#[serde(rename_all = "camelCase")]
pub struct CrossControl {
    pub id: &'static str,
    pub label: String,
    pub ok: bool,
    pub severity: ControlSeverity,
    pub message: String,
}

/// The set of statements.
pub struct Package {
    pub org: Id,
    pub period: StatementPeriod,
    pub framework: Framework,
    pub forms: Vec<Rc<FormRun>>,
    pub controls: Vec<CrossControl>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Package {
    pub fn form(&self, code: &str) -> Option<&FormRun> {
        self.forms
            .iter()
            .find(|f| f.edition.form == code)
            .map(|f| f.as_ref())
    }

    /// Errors that block the approval.
    pub fn blocking(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .forms
            .iter()
            .flat_map(|f| f.errors().map(|d| d.message.clone()))
            .collect();
        out.extend(
            self.diagnostics
                .iter()
                .filter(|d| d.severity() == Severity::Error)
                .map(|d| d.message.clone()),
        );
        out.extend(
            self.controls
                .iter()
                .filter(|c| !c.ok && c.severity == ControlSeverity::Error)
                .map(|c| c.message.clone()),
        );
        out
    }
}

/// Builds the set of statements for the period ending `to`.
pub fn package(
    ctx: &ReadCtx<'_>,
    org: &Id,
    to: NaiveDate,
    framework: Option<Framework>,
) -> Result<Package> {
    let mut b = Builder::new(ctx, org)?;
    let framework = match framework {
        Some(f) => f,
        None => b.framework(to.year())?,
    };
    let method = b.policy(to)?.cash_flow_method;
    let mut forms = Vec::new();
    for code in forms_of(framework, to, method) {
        forms.push(b.form(code, to, None)?);
    }
    let period = StatementPeriod::year_to(to);
    let mut p = Package {
        org: *org,
        period,
        framework,
        forms,
        controls: Vec::new(),
        diagnostics: Vec::new(),
    };
    controls::cross_controls(ctx, &mut p)?;
    framework_check(ctx, &mut p)?;
    Ok(p)
}

/// X12: the category of the year allows the framework (not simpler, ст. 11 Закону № 996-XIV).
fn framework_check(ctx: &ReadCtx<'_>, p: &mut Package) -> Result<()> {
    let year = p.period.year();
    let item = ctx.catalog_item_of(Organization::CODE, &p.org)?;
    let category = item
        .data_draft::<OrganizationData>()
        .strict()?
        .enterprise_category
        .map(Category::of)
        .or(store::category_record(ctx, &p.org, year)?.map(|r| r.category));
    if let Some(c) = category {
        let simplest = c.simplest_framework();
        let ok = p.framework >= simplest;
        controls::control(
            p,
            "X12",
            format!(
                "склад звітності ({}) не простіший, ніж дозволяє категорія ({})",
                p.framework.label(),
                c.label()
            ),
            ok,
            ControlSeverity::Error,
            format!(
                "для категорії «{}» потрібна {}",
                c.label(),
                simplest.label()
            ),
        );
        // Being a public-interest entity (ст. 12-1 Закону № 996-XIV) is not a field of the card:
        // only the category indicates it (the card never had a `pie` key, so none is read).
        if matches!(c, Category::Large) {
            p.diagnostics.push(
                Notice::new(
                    N::IfrsRequired,
                    "Підприємство має складати фінансову звітність за МСФЗ (ст. 12-1 Закону № 996-XIV): форми НП(С)БО формуються лише для довідки",
                )
                .into(),
            );
        }
    }
    Ok(())
}

/// Fingerprint of the ledger for the months of the period (the closing fingerprint of every month
/// from January to the end of the period).
pub fn fingerprint(ctx: &ReadCtx<'_>, org: &Id, period: StatementPeriod) -> Result<String> {
    let mut h = Sha256::new();
    let first = Period::of(period.from);
    let months: Vec<Period> = first.through(Period::of(period.to)).collect();
    // The months in one reading of the ledger.
    for fingerprint in module_sdk_ledger::closing::fingerprints(ctx, org, &months)? {
        h.update(fingerprint.as_bytes());
        h.update(b";");
    }
    Ok(hex::encode(h.finalize()))
}

/// Whether every month of the period is closed. A month that «потребує перезакриття» only because
/// of its analytics keeps its regulated figures (`ANALYTICS_ONLY`) and counts as closed, because
/// the statements read only the regulated figures.
pub fn months_closed(ctx: &ReadCtx<'_>, org: &Id, period: StatementPeriod) -> Result<bool> {
    let st = status(ctx, org, period.to.year())?;
    let mut to_judge = Vec::new();
    for m in st
        .months
        .iter()
        .filter(|m| m.period.month() <= period.to.month())
    {
        match m.status {
            MonthStatus::Closed | MonthStatus::BeforeStart => {}
            MonthStatus::NeedsReclose => to_judge.push(m.period),
            _ => return Ok(false),
        }
    }
    module_sdk_ledger::closing::regulated_current(ctx, org, &to_judge)
}

/// The snapshot data: exact and presented values of every form.
pub fn snapshot_data(p: &Package) -> Value {
    let forms: Vec<SnapshotForm<'_>> = p
        .forms
        .iter()
        .map(|f| {
            let mut exact = serde_json::Map::new();
            let mut presented = serde_json::Map::new();
            for c in &f.columns {
                exact.insert(
                    c.key.to_string(),
                    json!(
                        c.exact
                            .values
                            .iter()
                            .map(|(k, v)| (k.clone(), v.to_scaled()))
                            .collect::<std::collections::BTreeMap<_, _>>()
                    ),
                );
                presented.insert(c.key.to_string(), json!(c.presented.units()));
            }
            SnapshotForm {
                form: &f.edition.form,
                edition: &f.edition.edition,
                exact,
                presented,
                tables: f
                    .tables
                    .iter()
                    .map(|t| SnapshotTable {
                        code: &t.code,
                        presented: &t.presented,
                    })
                    .collect(),
                sources: f.columns.iter().map(|c| (c.key, c.source)).collect(),
            }
        })
        .collect();
    serde_json::to_value(Snapshot {
        forms,
        controls: &p.controls,
    })
    // saturate: a view of plain fields always serializes
    .unwrap_or_default()
}

/// The data of a snapshot of the approved statements (`pri_statements_runs.data`): the forms with
/// their exact and presented values, the controls between them.
#[derive(Serialize)]
struct Snapshot<'a> {
    forms: Vec<SnapshotForm<'a>>,
    controls: &'a [CrossControl],
}

/// A form of a snapshot: the values by column key, the tables, the sources of the columns.
#[derive(Serialize)]
struct SnapshotForm<'a> {
    form: &'a str,
    edition: &'a str,
    exact: serde_json::Map<String, Value>,
    presented: serde_json::Map<String, Value>,
    tables: Vec<SnapshotTable<'a>>,
    sources: std::collections::BTreeMap<&'a str, ColumnSource>,
}

/// A table of a snapshot form, with its presented values.
#[derive(Serialize)]
struct SnapshotTable<'a> {
    code: &'a str,
    presented: &'a crate::domain::table::TableUnits,
}

/// Approves the statements of the period: refuses with the list of errors, otherwise stores a
/// snapshot (status `APPROVED`). The errors are those of the reporting rules (gate `Approve`;
/// `crate::rules::invariants`). The registry runs them for the month of `to` and records their
/// findings, the same set that [`Package::blocking`] lists.
pub fn approve(ctx: &mut WriteCtx<'_>, org: &Id, to: NaiveDate, reason: &str) -> Result<StoredRun> {
    let mut diagnostics = ctx.check_rules(
        org,
        Period::of(to),
        &module_sdk_ledger::RuleScope::area(crate::rules::invariants::REPORTING),
        module_sdk_ledger::Gate::Approve,
    )?;
    // A closed month of the period that changed after its closing has to be re-closed first,
    // because the figures of the statements rest on it (`engine.closed_month_is_current`, Ap·Bus).
    diagnostics.extend(ctx.check_rules(
        org,
        Period::of(to),
        &module_sdk_ledger::RuleScope::rules(&[
            module_sdk_ledger::closing::CLOSED_MONTH_IS_CURRENT,
        ]),
        module_sdk_ledger::Gate::Approve,
    )?);
    let blocking: Vec<String> = diagnostics
        .into_iter()
        .filter(|d| d.severity() == Severity::Error)
        .map(|d| d.message)
        .collect();
    let read = ctx.read();
    let p = package(&read, org, to, None)?;
    if !blocking.is_empty() {
        let shown: Vec<String> = blocking.iter().take(10).cloned().collect();
        return Err(Error::business(format!(
            "Звітність не можна затвердити, доки є помилки ({}): {}",
            blocking.len(),
            shown.join("; ")
        )));
    }
    let mut data = snapshot_data(&p);
    data[MONTHS_CLOSED] = json!(months_closed(&read, org, p.period)?);
    // The business date of the approval: the splits and consolidations of shares up to it are in
    // section IV of form 2 (П(С)БО 24 п. 15).
    data["approvedOn"] = json!(read.today());
    let period = tax_period_of(to);
    let run = StoredRun {
        id: Id::new(),
        period_type: period.kind().code(),
        period_month: period.end().month(),
        period_year: period.end().year(),
        framework: p.framework.code().to_string(),
        status: store::RunStatus::Approved,
        fingerprint: fingerprint(&read, org, p.period)?,
        data,
        reason: reason.trim().to_string(),
        created_at: store::run_created_now(ctx.app()),
    };
    store::insert_run(ctx, org, &run)?;
    Ok(run)
}

/// The current status of an approved snapshot of the statements, as `statements.approval.list` and
/// `statements.package.get` show it: the stored status ([`store::RunStatus`]), or `STALE` when the
/// period changed after the approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, module_sdk_ledger::CodeEnum)]
pub enum RunState {
    #[value(code = "APPROVED", label = "Затверджено")]
    Approved,
    #[value(code = "FILED", label = "Подано")]
    Filed,
    /// The ledger of the period changed or a month of it was reopened after the approval.
    #[value(code = "STALE", label = "Дані змінилися після затвердження")]
    Stale,
    /// A later approval of the same period replaced it.
    #[value(code = "SUPERSEDED", label = "Замінено пізнішим затвердженням")]
    Superseded,
}

module_sdk_ledger::labelled_codes!(RunState, "StatementsRunState");

impl RunState {
    /// Approved or filed, and the period unchanged since: the statements are in force.
    pub fn in_force(self) -> bool {
        matches!(self, RunState::Approved | RunState::Filed)
    }
}

/// The snapshot key of approved statements that records whether every month of the period was
/// closed when they were approved ([`months_closed`]; a reopened month makes them `STALE`).
const MONTHS_CLOSED: &str = "monthsClosed";
/// The name of [`MONTHS_CLOSED`] in the error about a damaged snapshot.
const MONTHS_CLOSED_LABEL: &str = "Місяці періоду закрито на дату затвердження";

/// The current status of a stored snapshot: `STALE` when the ledger of the period changed after the
/// approval or a month of the period was reopened.
pub fn effective_status(ctx: &ReadCtx<'_>, org: &Id, run: &StoredRun) -> Result<RunState> {
    if run.status == store::RunStatus::Superseded {
        return Ok(RunState::Superseded);
    }
    let Some(to) = NaiveDate::from_ymd_opt(run.period_year, run.period_month, 1)
        .and_then(|d| d.checked_add_months(chrono::Months::new(1)))
        .and_then(|d| d.pred_opt())
    else {
        return Ok(RunState::Approved);
    };
    let period = StatementPeriod::year_to(to);
    let changed = fingerprint(ctx, org, period)? != run.fingerprint;
    // The flag that the approval wrote (empty if the snapshot has none); a damaged one is an error
    // that names it, not «not closed».
    let closed_then = value::boolean(
        MONTHS_CLOSED,
        MONTHS_CLOSED_LABEL,
        run.data.get(MONTHS_CLOSED),
    )?;
    let reopened = closed_then == Some(true) && !months_closed(ctx, org, period)?;
    if changed || reopened {
        return Ok(RunState::Stale);
    }
    Ok(if run.status == store::RunStatus::Filed {
        RunState::Filed
    } else {
        RunState::Approved
    })
}

/// The label of where a column comes from (for the views).
pub fn source_label(s: ColumnSource) -> &'static str {
    match s {
        ColumnSource::Ledger => "дані обліку",
        ColumnSource::Manual => "введені порівняльні показники",
        ColumnSource::Import => "імпортовані порівняльні показники",
        ColumnSource::Snapshot => "затверджена звітність попереднього року",
        ColumnSource::Opening => "вступні залишки на день перед початком обліку",
    }
}
