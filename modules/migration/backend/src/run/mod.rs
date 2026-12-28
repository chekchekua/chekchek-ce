//! One migration run: reading → matching and creating the catalog items → the account map → rows of
//! the documents → saving and posting. `migration.preview` runs it as a dry run (nothing is kept),
//! `migration.import` for real; the report is the same.

mod asset_list;
mod balances;
mod catalog;
mod chart;
mod documents;
mod fop;
mod line;
mod lists;
mod people;
mod plan;
mod pre_start;
mod refs;
mod simplified;
mod stock_accounts;
mod stock_batches;
mod turnovers;

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use indexmap::IndexMap;
use module_sdk_ledger::prelude::*;

use crate::report::{MigrationNotice as N, Noticed};
use serde::Serialize;

use module_sdk_ledger::core_catalogs::{OrgKind, OrganizationData};
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::typed::{Kind, TypedRow};

use crate::batches::BatchDocument;
use crate::dict::normalize_name;
use crate::read::{self, FileError};
use crate::report::{Issue, Report};
use crate::request::Request;
use crate::sheet::fields::SheetKind;
use crate::sheet::{self, Sheet};

pub use catalog::Desired;
pub use lists::counterparty_kind;

/// A file read and recognized.
#[derive(Debug, Clone)]
pub struct FileResult {
    pub name: String,
    pub format: Option<&'static str>,
    pub encoding: Option<&'static str>,
    pub errors: Vec<Issue>,
    /// The warnings of reading (cut cells, columns): the codes of [`crate::read::Workbook`].
    pub warnings: Vec<Noticed>,
    pub sheets: Vec<Sheet>,
}

/// Reads and recognizes all files of a request.
pub fn read_files(req: &Request) -> Vec<FileResult> {
    req.files
        .iter()
        .enumerate()
        .map(|(i, f)| match read::read_file(&f.name, &f.bytes) {
            Ok(wb) => {
                let mut errors = Vec::new();
                let sheets: Vec<Sheet> = wb
                    .sheets
                    .iter()
                    .enumerate()
                    .map(|(j, raw)| sheet::recognize(i, &f.name, j, raw, req.sheet_override(i, j)))
                    .collect();
                for s in &sheets {
                    for e in &s.errors {
                        if s.rows.is_empty() && s.balances.is_empty() && e.row.is_none() {
                            errors.push(e.clone());
                        }
                    }
                }
                let warnings = wb
                    .warnings
                    .iter()
                    .map(|(code, text)| {
                        Noticed::of(
                            *code,
                            Issue {
                                file: Some(f.name.clone()),
                                message: format!("{}: {text}", f.name),
                                ..Default::default()
                            },
                        )
                    })
                    .collect();
                FileResult {
                    name: f.name.clone(),
                    format: Some(wb.format),
                    encoding: wb.encoding,
                    errors,
                    warnings,
                    sheets,
                }
            }
            Err(FileError { code, message }) => FileResult {
                name: f.name.clone(),
                format: None,
                encoding: None,
                errors: vec![Issue {
                    code: code.to_string(),
                    file: Some(f.name.clone()),
                    message,
                    ..Default::default()
                }],
                warnings: Vec::new(),
                sheets: Vec::new(),
            },
        })
        .collect()
}

/// What a fixed asset of a list brings to `assets.opening`.
#[derive(Debug, Clone, Default)]
pub struct AssetInfo {
    pub place: crate::report::Place,
    pub commissioned_on: Option<NaiveDate>,
    pub cost: Option<Amount>,
    pub accumulated: Option<Amount>,
    pub tax_cost: Option<Amount>,
    pub tax_accumulated: Option<Amount>,
    /// The write-downs before the balance date that revaluations have not covered (the limit of
    /// п. 138.2 абз. 4 ПКУ). A BAS card has no such field: it is a column the accountant adds.
    pub prior_writedowns: Option<Amount>,
    /// The impairment losses before the balances not reversed (п. 138.2 абз. 5).
    pub prior_impairment: Option<Amount>,
}

/// The state of a run.
pub struct Run<'r> {
    pub req: &'r Request,
    pub org_id: Id,
    pub org: CatalogItem,
    pub org_kind: OrgKind,
    /// The profile of the organization card, with defaults that depend on the kind of person: the
    /// flags of the areas that a migration fills (`balances::HiddenArea`).
    pub org_profile: module_sdk_ledger::OrgProfile,
    /// The organization is on the general system of taxation on the date of the balances
    /// (a ФОП on the single tax pays no ПДФО on his business income, `taxes.yaml`).
    pub org_general: bool,
    pub org_vat_payer: bool,
    pub batch: Id,
    pub report: Report,
    pub chart: Chart,
    cache: HashMap<String, Vec<CatalogItem>>,
    links: HashMap<(String, String), Id>,
    created: HashSet<Id>,
    /// The item cards created with the default kind: the file does not say it.
    kind_unknown: HashSet<Id>,
    /// The assets of the lists, in the order of the files (as [`documents::Plan::assets`]).
    assets: IndexMap<Id, AssetInfo>,
    /// The names and the inventory numbers of the rows of the lists that have an error.
    refused_assets: HashSet<String>,
    /// Documents written by the run (for the journal).
    pub documents: Vec<BatchDocument>,
    expense_default_warned: bool,
    /// A ФОП: the net credit balance of 401 in the files (not transferred, run/fop.rs).
    fop_file_own_funds: Option<Amount>,
}

impl Run<'_> {
    /// The organization is a ФОП.
    pub fn org_fop(&self) -> bool {
        self.org_kind == OrgKind::Fop
    }
}

/// The result of a run.
pub struct Outcome {
    pub report: Report,
    pub json: crate::report::MigrationReport,
    pub documents: Vec<BatchDocument>,
    pub batch: Id,
}

/// The organization or 1004 «Організацію не знайдено».
pub fn organization(ctx: &dyn module_sdk_ledger::BoundedReads, org: &Id) -> Result<CatalogItem> {
    ctx.catalog_item_of(Organization::CODE, org)
        .map_err(|_| Error::not_found("catalog", org, "Організацію не знайдено"))
}

/// Runs the migration of `req`.
pub fn run(ctx: &mut WriteCtx<'_>, req: &Request) -> Result<Outcome> {
    let org = organization(&ctx.read(), &req.org)?;
    crate::dict::norm_reset();
    let files = read_files(req);
    let sheets: Vec<Sheet> = files.iter().flat_map(|f| f.sheets.clone()).collect();
    let has_balances = sheets.iter().any(Sheet::is_balances);
    // The data from 1 January (`run/turnovers.rs`, `run/pre_start.rs`) are dated as the balances.
    let has_pre_start = sheets.iter().any(|s| {
        matches!(
            s.kind,
            Some(SheetKind::Turnovers | SheetKind::CashFlows | SheetKind::Equity)
        )
    });
    if (has_balances || has_pre_start) && req.date.is_none() {
        return Err(Error::field("date", "Вкажіть дату залишків"));
    }

    let mut r = Run::start(ctx, req, org)?;
    r.report_reading(&files, &sheets);
    r.lists(ctx, &sheets)?;
    if let Some(d) = req.date {
        r.balances(ctx, &sheets, d)?;
        if r.org_fop() && has_balances {
            r.fop_income_hint(d);
        }
    }
    let json = r.report.to_output();
    Ok(Outcome {
        json,
        documents: r.documents,
        batch: r.batch,
        report: r.report,
    })
}

impl<'r> Run<'r> {
    /// A run for the organization with nothing done yet.
    fn start(ctx: &WriteCtx<'_>, req: &'r Request, org: CatalogItem) -> Result<Self> {
        // A ФОП gets the same documents, plus the entrepreneur's own funds (run/fop.rs).
        let org_kind = OrgKind::of(&org)?;
        let Some(org_profile) = ctx.read().org_profile(&org.id)? else {
            return Err(Error::not_found(
                "catalog",
                org.id,
                "Організацію не знайдено",
            ));
        };
        let (org_vat_payer, org_general) = taxation(&ctx.read(), &org, req.date)?;
        Ok(Run {
            req,
            org_id: org.id,
            org_kind,
            org_profile,
            org_general,
            org_vat_payer,
            batch: Id::new(),
            report: Report::new(),
            chart: ctx.chart()?,
            cache: HashMap::new(),
            links: crate::links::load(&ctx.read(), &org.id)?,
            created: HashSet::new(),
            kind_unknown: HashSet::new(),
            assets: IndexMap::new(),
            refused_assets: HashSet::new(),
            documents: Vec::new(),
            expense_default_warned: false,
            fop_file_own_funds: None,
            org,
        })
    }

    /// The errors and the warnings of the files and the sheets, and what does not agree between an
    /// ОСВ and the choice of the accountant: the date of the balances and the organization.
    fn report_reading(&mut self, files: &[FileResult], sheets: &[Sheet]) {
        self.report.date = self.req.date;
        for f in files {
            for e in &f.errors {
                self.report.error(e.clone());
            }
            for w in &f.warnings {
                self.report.notice(w.clone());
            }
        }
        for s in sheets {
            for e in &s.errors {
                self.report.error(e.clone());
            }
            for w in &s.warnings {
                self.report.notice(w.clone());
            }
            if let (Some(osv), Some(date)) = (&s.osv, self.req.date) {
                self.check_osv(s, osv, date);
            }
        }
    }

    fn check_osv(&mut self, s: &Sheet, osv: &sheet::OsvInfo, date: NaiveDate) {
        if let Some(period) = osv.period.filter(|p| p.to != date) {
            self.report.error(Issue {
                code: "period_mismatch".into(),
                file: Some(s.file_name.clone()),
                sheet: Some(s.sheet),
                message: format!(
                    "{}: відомість містить сальдо на {}, а дата залишків — {}",
                    s.file_name,
                    module_sdk_ledger::kernel::format_date_ua(period.to),
                    module_sdk_ledger::kernel::format_date_ua(date)
                ),
                ..Default::default()
            });
        }
        if let Some(name) = &osv.org_name
            && normalize_name(name) != normalize_name(&self.org.name)
        {
            self.report.notice(Noticed::of(
                N::OrgNameMismatch,
                Issue {
                    file: Some(s.file_name.clone()),
                    message: format!(
                        "{}: відомість сформовано для «{name}», а поточна організація — «{}»",
                        s.file_name, self.org.name
                    ),
                    ..Default::default()
                },
            ));
        }
    }
}

/// Whether the organization is a VAT payer and whether it is on the general system: on the date of
/// the balances by the dated history of the tax profile (else the card), without a date by the card.
fn taxation(ctx: &ReadCtx<'_>, org: &CatalogItem, date: Option<NaiveDate>) -> Result<(bool, bool)> {
    if let Some(date) = date {
        let system = ctx.tax_profile(&org.id, date)?.tax_system;
        return Ok((ctx.is_vat_payer(&org.id, date)?, system.is_general()));
    }
    let f = OrganizationData::F;
    // A blank value means the general system, as in `TaxSystem::parse`; a damaged value is an error
    // of the field.
    let system = match org.data.read(f.tax_system)? {
        Some(t) => t.tax_system(),
        None => module_sdk_ledger::TaxSystem::parse(""),
    };
    Ok((org.data.read_or_default(f.vat_payer)?, system.is_general()))
}

/// A field of a kind of table, offered when choosing the field for a column.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[schemars(rename = "MigrationKindField")]
pub struct KindField {
    pub field: String,
    pub label: String,
}

/// A sheet of a file as `migration.analyze` recognized it.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "MigrationSheet")]
pub struct SheetAnalysis {
    pub sheet: usize,
    pub title: String,
    /// The table kind (`counterparties`, `items`, `trial_balance`, …); `None` if not recognized.
    pub kind: Option<String>,
    pub kind_label: Option<String>,
    /// How sure the recognition is, 0–100.
    pub confidence: u32,
    pub header_row: usize,
    pub row_count: usize,
    pub columns: Vec<crate::sheet::Column>,
    /// The fields of the kind.
    pub fields: Vec<KindField>,
    /// The first rows as text.
    pub sample: Vec<Vec<String>>,
    pub errors: Vec<Issue>,
    pub warnings: Vec<Issue>,
    /// «ОСВ по рахунку»: the account.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period: Option<Option<crate::sheet::OsvPeriod>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub org_name: Option<Option<String>>,
    /// Our subconto kinds of the levels 1, 2, 3 (`drop`, `currency`, `batch`, `null`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub levels: Option<Vec<Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level_names: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indicators: Option<Vec<String>>,
}

/// A file as `migration.analyze` read it.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[schemars(rename = "MigrationFile")]
pub struct FileAnalysis {
    pub name: String,
    /// `xlsx`, `csv`, `xml`, `mxl`, …; `None` if the file was not read.
    pub format: Option<&'static str>,
    pub encoding: Option<&'static str>,
    pub errors: Vec<Issue>,
    pub sheets: Vec<SheetAnalysis>,
}

/// The result of `migration.analyze`.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[schemars(rename = "MigrationAnalysis")]
pub struct Analysis {
    pub files: Vec<FileAnalysis>,
}

/// Analyzes the files for `migration.analyze`.
pub fn analyze(req: &Request) -> Analysis {
    let files = read_files(req)
        .into_iter()
        .map(|f| {
            let kind_of = |s: &Sheet| s.kind.and_then(|k| crate::dict::dict().kinds.get(k.code()));
            let sheets: Vec<SheetAnalysis> = f
                .sheets
                .iter()
                .map(|s| {
                    let osv = s.osv.as_ref();
                    SheetAnalysis {
                        sheet: s.sheet,
                        title: s.title.clone(),
                        kind: s.kind.map(|k| k.code().to_string()),
                        kind_label: kind_of(s).map(|k| k.label.clone()).or_else(|| {
                            (s.kind == Some(SheetKind::TrialBalance))
                                // term-exception: po-rakhunku: the name of the BAS report «Оборотно-сальдова відомість по рахунку» the file is recognised by (TM1b2)
                                .then(|| "Оборотно-сальдова відомість по рахунку".to_string())
                        }),
                        confidence: s.confidence,
                        header_row: s.header_row,
                        row_count: if s.kind == Some(SheetKind::TrialBalance) {
                            s.balances.len()
                        } else {
                            s.rows.len()
                        },
                        columns: s.columns.clone(),
                        // Lists the fields of the kind, for choosing the field of a column.
                        fields: kind_of(s)
                            .map(|k| {
                                k.fields
                                    .iter()
                                    .map(|(f, d)| KindField {
                                        field: f.clone(),
                                        label: d.label.clone(),
                                    })
                                    .collect()
                            })
                            // saturate: a structure of ids, dates and texts always serializes
                            .unwrap_or_default(),
                        sample: s.sample.clone(),
                        errors: s.errors.clone(),
                        warnings: s.warnings.iter().map(|w| Issue::clone(w)).collect(),
                        account: osv.map(|o| o.account.clone()),
                        period: osv.map(|o| o.period),
                        org_name: osv.map(|o| o.org_name.clone()),
                        levels: osv.map(|o| {
                            o.levels
                                .iter()
                                .map(|l| l.map(|l| l.code().to_string()))
                                .collect()
                        }),
                        level_names: osv.map(|o| o.level_names.clone()),
                        indicators: osv
                            .map(|o| o.indicators.iter().map(|i| i.code().to_string()).collect()),
                    }
                })
                .collect();
            let unread =
                f.format.is_some() && !f.errors.is_empty() && f.sheets.iter().all(Sheet::is_unread);
            FileAnalysis {
                name: f.name,
                format: f.format,
                encoding: f.encoding,
                errors: f.errors,
                sheets: if unread { Vec::new() } else { sheets },
            }
        })
        .collect();
    Analysis { files }
}
