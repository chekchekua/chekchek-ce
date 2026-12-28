//! `regforms.form.list {org?, year?}`: the regulated reports registered in the application: what
//! can be built, for which periods, in which states and with which annexes. With `org` and `year`,
//! every form also gives the tax status of the organization in each of its periods of that year
//! (`taxStatus`), because whether the organization files a form depends on the status in the
//! reporting period, not today's (a ФОП who is not a VAT payer from 1 January still sees the VAT
//! return for December). The server decides this itself (`visible`, `hiddenReason`) by the
//! conditions that the form's module declared, and names the tab of the form (`area`, `areaLabel`);
//! see [`crate::audience`].
//!
//! `area` is the tab that a module's screen opens on (`/regforms?module=<area>`). If the build has
//! forms on it but the caller may view none of them, the response is the rejection 1007
//! `NO_PERMISSION` for the form in force among them: the «Немає доступу» page with the reason, not
//! an empty list that reads «no forms in this version». A tab with no forms in the build returns an
//! empty list; the list itself is the same with or without `area`.

use engine::usecase::Query;
use engine::{ReadCtx, Result};
use kernel::{Month, Period, Year};
use serde::Serialize;

use crate::audience::{self, PayerKind, StatusInPeriod};
use crate::blank::{GraphSpec, TableSpec};
use crate::document::{DocState, FieldSpec};
use crate::format::XmlFormat;
use crate::package::{FormPackage, ReportSource};
use crate::period::ReportPeriod;
use crate::{autofill, registry, schemas};
use kernel::TaxPeriodKind;

engine::input! {
    pub struct ListInput {
        org: "uuid",
        // not-a-norm: technical: the year bounds in the request schema (2000–2099) check the input,
        // they are not a norm
        year: ["integer", {"number_between": [2000, 2099]}],
        area: ["string", {"max_length": 64}],
    }
}

/// `regforms.form.list`.
pub struct RegformsFormList;

/// The list alone reads by key; with an organization and a year it is a computation of the year.
impl engine::usecase::SpeedOf for RegformsFormList {
    type Input = ListInput;
    const RULE: &'static str = "Швидко без org і year (перелік форм збірки); з org і year — обчислення: податковий статус і подання за періодами року";
    fn speed_of(input: &ListInput) -> engine::usecase::ReadClass {
        if input.org.is_some() && input.year.is_some() {
            engine::usecase::ReadClass::SlowOnLargeData
        } else {
            engine::usecase::ReadClass::Fast
        }
    }
}

/// An annex or a linked form.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RegformFormRef")]
pub struct FormRef {
    pub code: String,
    pub title: String,
    /// Lines of the annex described by the module (`tag`, `line`, `label`); empty for linked forms,
    /// which are listed as separate forms.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldSpec>,
    /// Tables of the annex ([`TableSpec`]): number, name, columns, sections.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tables: Vec<TableSpec>,
    /// Names of its line columns ([`GraphSpec`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub graphs: Vec<GraphSpec>,
}

/// A registered form.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RegformFormInfo")]
pub struct FormInfo {
    pub code: String,
    pub title: String,
    pub module: String,
    /// Name of that module (`Місцеві податки`), used as the label of the module filter.
    pub module_label: String,
    /// The format of the files: `DPS` (наказ № 729) or `DERZHSTAT` (форми Держстату).
    pub format: XmlFormat,
    pub norm: String,
    pub period_kinds: Vec<TaxPeriodKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_from: Option<Period>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_to: Option<Period>,
    /// Document type the form is made for (tax invoice), if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub per_document: Option<String>,
    /// The cards of a catalog the form is made for as well (a gig contract for the notice of
    /// hire), if any: `document` of the request is then the id of the card.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub per_card: Option<crate::package::CardBasis>,
    /// States the XSD of the form supports.
    pub states: Vec<DocState>,
    pub annexes: Vec<FormRef>,
    pub linked: Vec<FormRef>,
    /// Lines of the main form described by the module: «Рядок 1.1 — ПДВ за основною ставкою —
    /// R11GB».
    pub fields: Vec<FieldSpec>,
    /// Tables of the main form ([`TableSpec`]); their columns are in `fields`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tables: Vec<TableSpec>,
    /// Names of the line columns of the main form (the months of a quarter in F0500111).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub graphs: Vec<GraphSpec>,
    /// Filing deadline rule: calendar days after the end of the period (п. 49.18 ПКУ) for the
    /// period kinds of the form; absent for forms made for a document.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub deadline_days: Vec<DeadlineRule>,
    /// The module report the values come from (`{report, params}`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<ReportSource>,
    /// Request parameters (`params.<name>`) as form fields: the client asks for them before
    /// building (e.g. the community of a local tax declaration).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<engine::FieldMeta>,
    /// The deadline is a day of the period itself, `{month, day}` (20 February of an annual
    /// declaration of local taxes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deadline_in_period: Option<DeadlineDay>,
    /// The tax status of the organization `org` in every period of the form in `year` (only when
    /// both are given; document-based forms have none).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tax_status: Vec<PeriodTaxStatus>,
    /// Deadlines set as a day of a month after the period, with their validity dates (financial
    /// statements filed on their own, Порядок № 419 п. 5).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub period_deadlines: Vec<crate::package::PeriodDeadline>,
    /// The periods of `year` the organization files the form for, if the form's module decides
    /// this; if absent, every period of its kinds.
    // [`crate::package::FormPackage::filed_for`]: the profit tax return depends on the taxpayer's regime, the VAT return on the payer's reporting period (a month, or the quarter of a ФОП, п. 202.3 ПКУ). A plain comment because of the `api.module regforms` budget (`MODULE_FULL_BUDGET`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filed_periods: Option<Vec<ReportPeriod>>,
    /// Those rules as text for the card of the form (to whom and by when).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deadline_text: Option<String>,
    /// The organization `org` files the form in `year`; always `true` without `org`.
    // Decided by the organization's profile and the tax status of some reporting period of `year`
    // (`taxStatus`), or the status on today when the form has no period in the year
    // (document-based). The form's module declares the conditions (`crate::audience`).
    pub visible: bool,
    /// Why the organization does not file the form (only when `visible` is `false`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden_reason: Option<String>,
    /// The «Регламентована звітність» tab the form is on (`derzhstat` for the Держстат forms,
    /// otherwise the tab its module declared, otherwise the module), used as the filter
    /// `/regforms?module=<area>`.
    pub area: String,
    /// The label of the tab.
    pub area_label: String,
    /// Which payer the form is for, when the DPS has separate forms for a legal entity (`J…`) and
    /// for a ФОП (`F…`): `LEGAL` or `FOP`; if absent, the form fits both.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payer_kind: Option<PayerKind>,
}

/// The tax status of an organization in a reporting period: every status in force on some day of it
/// (one, or two if the status changes within the period).
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RegformPeriodTaxStatus")]
pub struct PeriodTaxStatus {
    pub period: ReportPeriod,
    pub statuses: Vec<TaxStatusInfo>,
    /// The period ends before the start of accounting in the program: not the program's to file.
    // `engine::closing::accounting_start`, the same rule as «До початку обліку» in the closing.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub before_start: bool,
    /// Стан подання форми за період (лише з `org`).
    // ([`crate::filing`]): what the grid cell shows, the same state as in the reporting calendar
    // and the declaration document
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filing: Option<crate::filing::FilingState>,
}

/// A tax status: the system (`organization.taxSystem`: `GENERAL`, `SINGLE_<n>`) and the VAT
/// payer status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RegformTaxStatus")]
pub struct TaxStatusInfo {
    pub tax_system: String,
    pub vat_payer: bool,
}

/// The periods of `kinds` in `year`, ordered by their end dates.
fn periods_of(year: Year, kinds: &[TaxPeriodKind]) -> Vec<ReportPeriod> {
    let months = || Month::all().map(move |m| Period::from_parts(year, m));
    let mut out = Vec::new();
    for kind in kinds {
        match kind {
            TaxPeriodKind::Month => out.extend(months().map(ReportPeriod::month)),
            TaxPeriodKind::Quarter => out.extend(
                months()
                    .filter(|m| m.is_quarter_end())
                    .map(ReportPeriod::quarter_of),
            ),
            TaxPeriodKind::HalfYear => out.push(ReportPeriod::half_year(year)),
            TaxPeriodKind::NineMonths => out.push(ReportPeriod::nine_months(year)),
            TaxPeriodKind::Year => out.push(ReportPeriod::year(year)),
        }
    }
    out
}

/// The tax statuses of the reporting periods of the year a form has; none for a form
/// made for a document and without the statuses of a year.
fn tax_status_of(
    p: &crate::FormPackage,
    by_month: Option<&(Year, Vec<Vec<engine::tax_profile::DatedTaxStatus>>)>,
    start: Option<chrono::NaiveDate>,
    book: Option<&crate::filing::FilingBook>,
) -> Vec<PeriodTaxStatus> {
    match by_month {
        Some((year, months)) if p.per_document.is_none() => periods_of(*year, &p.period_kinds)
            .into_iter()
            .filter(|period| p.applies_to(period).is_ok())
            .map(|period| PeriodTaxStatus {
                period,
                statuses: statuses_of(period, months),
                before_start: start.is_some_and(|s| period.last_day() < s),
                filing: book.map(|b| b.state(&p.code, &period, None)),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Computes the list's `visible` and `hiddenReason`, that is, whether the organization of `profile`
/// files the form: decided by the statuses of its periods in the year, or without them by the
/// status on today; without an organization, every form.
fn filed_of(
    p: &crate::FormPackage,
    profile: Option<&engine::sections::OrgProfile>,
    tax_status: &[PeriodTaxStatus],
) -> std::result::Result<(), String> {
    let Some(profile) = profile else {
        return Ok(());
    };
    let statuses: Vec<StatusInPeriod<'_>> = tax_status
        .iter()
        .flat_map(|t| &t.statuses)
        .map(|s| StatusInPeriod {
            tax_system: &s.tax_system,
            vat_payer: s.vat_payer,
        })
        .collect();
    audience::filed_by(p, profile, &statuses)
}

/// Whether the organization `org` files the form `form` in `year` (without a year, by the status on
/// today): the rule of `regforms.form.list {org, year}` for one form, given to the engine for
/// `shown` of a `REGFORM` target (`ui.target.resolve`). `None` if there is no such form.
pub fn filing(
    ctx: &ReadCtx<'_>,
    form: &str,
    org: &kernel::Id,
    year: Option<i32>,
) -> Result<Option<std::result::Result<(), String>>> {
    let Some(f) = registry::all(ctx)
        .into_iter()
        .find(|f| f.package.code == form)
    else {
        return Ok(None);
    };
    let by_month = match year {
        Some(y) => {
            let y = Year::new(y).map_err(|e| engine::Error::field("year", e.to_string()))?;
            Some((
                y,
                engine::tax_profile::history::statuses_by_month(ctx, org, y.get())?,
            ))
        }
        None => None,
    };
    let start = engine::closing::accounting_start(ctx, org)?;
    let profile = ctx.org_profile(org)?;
    let tax_status = tax_status_of(&f.package, by_month.as_ref(), start, None);
    let by_status = filed_of(&f.package, profile.as_ref(), &tax_status);
    let Some((year, _)) = by_month.filter(|_| by_status.is_ok()) else {
        return Ok(Some(by_status));
    };
    let periods = periods_filed(ctx, &f.package, org, year)?;
    Ok(Some(some_period(periods.as_deref())))
}

/// The statuses of the months of a period, in order and without repeats.
pub(crate) fn statuses_of(
    period: ReportPeriod,
    by_month: &[Vec<engine::tax_profile::DatedTaxStatus>],
) -> Vec<TaxStatusInfo> {
    let mut out: Vec<TaxStatusInfo> = Vec::new();
    let months = Month::of(period.first_day())..=Month::of(period.last_day());
    for month in Month::all().filter(|m| months.contains(m)) {
        for s in by_month
            .get(usize::from(month.index0()))
            .into_iter()
            .flatten()
        {
            let info = TaxStatusInfo {
                tax_system: s.tax_system_code(),
                vat_payer: s.vat_payer,
            };
            if !out.contains(&info) {
                out.push(info);
            }
        }
    }
    out
}

/// A day within the period's year.
#[derive(Debug, Clone, Copy, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RegformDeadlineDay")]
pub struct DeadlineDay {
    pub month: u32,
    pub day: u32,
}

/// Days to file after the end of a period of a kind.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RegformDeadlineRule")]
pub struct DeadlineRule {
    pub period_kind: TaxPeriodKind,
    pub days: u32,
}

/// An annex (`blank` is the package that describes it) or a linked form (`None`: listed as a
/// separate form).
fn form_ref(code: &str, blank: Option<&FormPackage>) -> FormRef {
    FormRef {
        code: code.to_string(),
        title: schemas::embedded(code)
            .map(|e| e.title.to_string())
            // saturate: a form without an embedded schema has no title (the list shows the code)
            .unwrap_or_default(),
        // A linked form is described by its own list entry, not here.
        fields: match blank {
            Some(p) => p.specs(code).to_vec(),
            None => Vec::new(),
        },
        tables: match blank {
            Some(p) => p.tables_of(code).to_vec(),
            None => Vec::new(),
        },
        graphs: match blank {
            Some(p) => p.graphs_of(code).to_vec(),
            None => Vec::new(),
        },
    }
}

/// The deadline rule of a package for each of its period kinds: the days in force on `on`.
fn deadline_rules(
    cal: &engine::calendar::NormCalendar,
    p: &crate::FormPackage,
    on: chrono::NaiveDate,
) -> Result<Vec<DeadlineRule>> {
    let mut out = Vec::new();
    for kind in &p.period_kinds {
        if let Some(days) = p.deadline_days_for(cal, *kind, on)? {
            out.push(DeadlineRule {
                period_kind: *kind,
                days,
            });
        }
    }
    Ok(out)
}

/// The name of the module `module` (`Місцеві податки`).
fn module_label_of(ctx: &dyn engine::BoundedReads, module: &str) -> String {
    ctx.app()
        .modules()
        .iter()
        .find(|m| m.code == module)
        .map(|m| m.label.clone())
        // saturate: a form of a module the build does not have shows no module label
        .unwrap_or_default()
}

/// The «Регламентована звітність» tab the form `f` is on.
fn area_of(
    ctx: &dyn engine::BoundedReads,
    f: &registry::RegisteredForm,
    module_label: &str,
) -> audience::FormArea {
    audience::area_of(
        &f.package,
        registry::area_of(ctx, &f.module).as_ref(),
        &f.module,
        module_label,
    )
}

/// Rejects a tab whose forms the caller may not view: if the tab `area` has forms in the build but
/// the caller has `VIEW` on none of them, returns 1007 `NO_PERMISSION` for the form in force among
/// them (without `valid_to`), otherwise for the first. A tab without forms, or with one the caller
/// views, passes.
fn refuse_hidden_area(
    ctx: &dyn engine::InteractiveReads,
    all: &[std::sync::Arc<registry::RegisteredForm>],
    area: &str,
) -> Result<()> {
    let on_tab: Vec<_> = all
        .iter()
        .filter(|f| area_of(ctx, f, &module_label_of(ctx, &f.module)).code == area)
        .collect();
    if on_tab
        .iter()
        .any(|f| crate::access::can(ctx, &f.package.code, crate::access::VIEW))
    {
        return Ok(());
    }
    let named = on_tab
        .iter()
        .find(|f| f.package.valid_to.is_none())
        .or(on_tab.first());
    match named {
        Some(f) => ctx.access().require_code(
            &crate::access::perm(&f.package.code, crate::access::VIEW),
            Some(RegformsFormList::NAME),
        ),
        None => Ok(()),
    }
}

/// What the list tells about each form: for an organization and a year (when they are given), on
/// today. Everything read from the database is read once for all forms.
struct Asked<'c> {
    ctx: &'c (dyn engine::InteractiveReads + 'c),
    /// The books of the organization of a year, whose periods are looked through.
    computed: Option<(&'c ReadCtx<'c>, kernel::Id, Year)>,
    /// The statuses of the year's months.
    by_month: Option<(Year, Vec<Vec<engine::tax_profile::DatedTaxStatus>>)>,
    start: Option<chrono::NaiveDate>,
    /// The journal of submissions: the filing state of every cell.
    book: Option<crate::filing::FilingBook>,
    /// The profile of the organization (the status on today); a form is judged by the statuses of
    /// its periods of the year.
    profile: Option<engine::sections::OrgProfile>,
    /// The п. 49.18 ПКУ deadline days in force today.
    cal: engine::calendar::NormCalendar,
    today: chrono::NaiveDate,
}

impl<'c> Asked<'c> {
    fn load(
        phase: &engine::usecase::Phase<'c>,
        org: Option<kernel::Id>,
        year: Option<Year>,
    ) -> Result<Self> {
        let ctx = phase.bounded();
        let computed = match (org, year) {
            (Some(org), Some(year)) => {
                // The organization and the year make the call a computation (`speed_of`).
                let books = phase.scan().ok_or_else(|| {
                    engine::Error::internal(
                        "regforms.form.list з організацією й роком — обчислення",
                    )
                })?;
                Some((books, org, year))
            }
            _ => None,
        };
        Ok(Asked {
            ctx,
            by_month: computed
                .map(|(_, org, year)| {
                    engine::tax_profile::history::statuses_by_month(ctx, &org, year.get())
                        .map(|months| (year, months))
                })
                .transpose()?,
            start: match org {
                Some(org) => engine::closing::accounting_start(ctx, &org)?,
                None => None,
            },
            book: computed
                .map(|(_, org, _)| crate::filing::book(ctx, &org))
                .transpose()?,
            profile: match org {
                Some(org) => ctx.org_profile(&org)?,
                None => None,
            },
            cal: engine::calendar::NormCalendar::load(ctx)?,
            today: ctx.today(),
            computed,
        })
    }

    fn form_info(&self, f: &registry::RegisteredForm) -> Result<FormInfo> {
        let (ctx, p) = (self.ctx, &f.package);
        let module_label = module_label_of(ctx, &f.module);
        let tax_status = tax_status_of(p, self.by_month.as_ref(), self.start, self.book.as_ref());
        let filed_periods = self.filed_periods(p)?;
        let filed = filed_of(p, self.profile.as_ref(), &tax_status)
            .and_then(|()| some_period(filed_periods.as_deref()));
        let area = area_of(ctx, f, &module_label);
        Ok(FormInfo {
            code: p.code.clone(),
            title: p.title.clone(),
            module: f.module.clone(),
            module_label,
            format: p.format,
            norm: p.norm.clone(),
            period_kinds: p.period_kinds.clone(),
            valid_from: p.valid_from,
            valid_to: p.valid_to,
            per_document: p.per_document.clone(),
            per_card: p.per_card.clone(),
            states: states_of(p),
            annexes: p.annexes.iter().map(|c| form_ref(c, Some(p))).collect(),
            linked: p.linked.iter().map(|c| form_ref(c, None)).collect(),
            fields: p.specs(&p.code).to_vec(),
            tables: p.tables_of(&p.code).to_vec(),
            graphs: p.graphs_of(&p.code).to_vec(),
            deadline_days: deadline_rules(&self.cal, p, self.today)?,
            source: p.source.clone(),
            params: p.params.clone(),
            deadline_in_period: p
                .deadline_in_period_on(ctx, self.today)?
                .map(|(month, day)| DeadlineDay { month, day }),
            tax_status,
            period_deadlines: p.period_deadlines(ctx)?,
            filed_periods,
            deadline_text: p.deadline_text(),
            visible: filed.is_ok(),
            hidden_reason: filed.err(),
            area: area.code,
            area_label: area.label,
            payer_kind: p.payer,
        })
    }

    /// The periods of the year the organization files the form for, by the rule of its module
    /// ([`FormPackage::filed_for`]); `None` without the rule.
    fn filed_periods(&self, p: &FormPackage) -> Result<Option<Vec<ReportPeriod>>> {
        match self.computed {
            Some((books, org, year)) => periods_filed(books, p, &org, year),
            None => Ok(None),
        }
    }
}

/// The periods of `year` the organization files the form for ([`FormPackage::filed_for`]); `None`
/// without the rule.
fn periods_filed(
    ctx: &ReadCtx<'_>,
    p: &FormPackage,
    org: &kernel::Id,
    year: Year,
) -> Result<Option<Vec<ReportPeriod>>> {
    if p.filed_for.is_none() {
        return Ok(None);
    }
    let mut out = Vec::new();
    for period in periods_of(year, &p.period_kinds) {
        if p.files_period(ctx, org, &period)? {
            out.push(period);
        }
    }
    Ok(Some(out))
}

/// A form filed for no period of the year is not a form of the organization in it.
fn some_period(filed: Option<&[ReportPeriod]>) -> std::result::Result<(), String> {
    match filed {
        Some([]) => Err("Організація не подає цієї форми за жоден період року".into()),
        Some(_) | None => Ok(()),
    }
}

/// The states a document of the form can have (its schema has their marks).
fn states_of(p: &FormPackage) -> Vec<DocState> {
    schemas::schema(&p.code)
        .map(|s| {
            [DocState::Original, DocState::New, DocState::Clarifying]
                .into_iter()
                .filter(|st| autofill::state_problem(&s, *st).is_none())
                .collect()
        })
        // saturate: a form without a readable schema has no state to file (the start of the
        // program refuses such a package: `FormPackage::problems`)
        .unwrap_or_default()
}

impl Query for RegformsFormList {
    const NAME: &'static str = "regforms.form.list";
    /// Any signed-in user, but the list holds only the forms the caller may view
    /// (`regform:<код>:VIEW`): the method of the five «Регламентована звітність» screens of
    /// different sections (the baseline).
    const ACCESS: engine::usecase::Access = engine::usecase::Access::Public;
    const DESCRIPTION: &'static str =
        "Зареєстровані форми регламентованої звітності: періоди, стани, додатки";
    const LABELS: &'static [(&'static str, &'static str)] = super::LABELS;
    /// The list of forms is the registry of the build (a document form requests it without an
    /// organization), so this is a read by key. With an organization and a year it is a computation
    /// over the year (`filedPeriods`): the periods a form is filed for follow the organization's
    /// regimes (for the profit tax, by the income of the previous year from the books: form 2-м,
    /// line 2280), plus the filing state of every cell.
    type Speed = engine::usecase::DependsOnParams<Self>;
    type Input = ListInput;
    type Output = Vec<FormInfo>;

    fn result_schema() -> Option<serde_json::Value> {
        engine::usecase::result_schema_of::<Self::Output>()
    }

    fn execute<'c>(
        &self,
        input: ListInput,
        phase: &'c engine::usecase::Phase<'c>,
    ) -> Result<Vec<FormInfo>> {
        let ctx = phase.bounded();
        let all = registry::all(ctx);
        if let Some(area) = input.area.as_deref() {
            refuse_hidden_area(ctx, &all, area)?;
        }
        let forms: Vec<_> = all
            .into_iter()
            .filter(|f| crate::access::can(ctx, &f.package.code, crate::access::VIEW))
            .collect();
        let year = input
            .year
            .map(|y| {
                i32::try_from(y)
                    .map_err(|e| e.to_string())
                    .and_then(|y| Year::new(y).map_err(|e| e.to_string()))
                    .map_err(|e| engine::Error::field("year", e))
            })
            .transpose()?;

        let asked = Asked::load(phase, input.org.map(|org| *org), year)?;
        forms.iter().map(|f| asked.form_info(f)).collect()
    }
}
