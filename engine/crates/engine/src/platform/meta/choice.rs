//! Choice parameters and field links (1C «параметри вибору» / «зв'язки параметрів вибору»).
//!
//! One resolver serves three consumers:
//! * picker lists: [`list_conds`] turns the conditions of a field into a [`ListConds`] for
//!   `catalog.list` / `doc.list` / `meta.accounts`;
//! * field links: [`apply_links_document`] (`doc.recalculate {changed}`, `doc.new`) and [`links`]
//!   (`choice.links.calculate`) clear a dependent field that no longer satisfies its strict
//!   conditions, and fill a blank one from `fillFrom` or with the only candidate (`autoFill`);
//! * save-time checks: [`validate_document`], [`validate_catalog_item`],
//!   [`validate_report_params`]; strict violations are errors when posting and warnings in a draft.
//!
//! Implicit rules I1–I6 are added to the metadata by `App::build` ([`add_implicit_rules`]);
//! [`choice_errors`] checks the declarations. The client never evaluates conditions itself.

mod conditions;
mod links;
mod new_item;
mod rules;
mod validate;

pub use conditions::fill_placeholder;
use conditions::{Cond, CondKind, check, lowercase_first, resolve, violations};
pub(crate) use links::fill_only_candidates;
pub(crate) use links::{Loc, card_preview, parse_path};
pub use links::{apply_links_document, links};
use links::{option_of, row_label, take_tables};
pub use new_item::{NewItemTemplate, new_item, new_item_data};
pub(crate) use rules::{TargetFields, TypeInfo, add_implicit_rules, choice_errors};
use validate::{address_part, address_row};
pub use validate::{
    header_value_fits, validate_catalog_item, validate_document, validate_policy_options,
    validate_report_params,
};

use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use chrono::NaiveDate;
use indexmap::IndexMap;
use kernel::Id;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use kernel::Period;

use crate::app::App;
use crate::catalog::CatalogItem;
use crate::ctx::ReadCtx;
use crate::document::{DocFilter, DocStatus, Document};
use crate::error::{Error, FieldError, Result};
use crate::fields::{Fields, Row};
use crate::meta::derived::{self, DeriveScope, Judgement};
use crate::meta::{
    CatalogTypeMeta, ChoiceContextKey, ChoiceParam, ChoiceSource, EnumValue, FieldKind, FieldMeta,
    RefKind, TableMeta,
};
use crate::platform::analytics::resolve::TypeFacts;
use crate::platform::ledger::accounts::Chart;

/// Form of a choice request: `"document:<type>"`, `"catalog:<type>"`, `"report:<code>"`,
/// `"policy:<module>"` (the module's section of the accounting policy, `meta.policyOptions`),
/// `"register:<code>"` (a record of an information register entered by hand: its dimensions and
/// values, `meta.infoRegisters`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChoiceForm {
    Document(String),
    Catalog(String),
    Report(String),
    Policy(String),
    Register(String),
}

impl ChoiceForm {
    /// Parses `"document:<type>"` / `"catalog:<type>"` / `"report:<code>"`.
    pub fn parse(s: &str) -> Option<Self> {
        let (kind, code) = s.split_once(':')?;
        if code.is_empty() {
            return None;
        }
        match kind {
            "document" => Some(ChoiceForm::Document(code.to_string())),
            "catalog" => Some(ChoiceForm::Catalog(code.to_string())),
            "report" => Some(ChoiceForm::Report(code.to_string())),
            "policy" => Some(ChoiceForm::Policy(code.to_string())),
            "register" => Some(ChoiceForm::Register(code.to_string())),
            _ => None,
        }
    }

    /// `"document:<type>"` etc.
    pub fn code(&self) -> String {
        match self {
            ChoiceForm::Document(c) => format!("document:{c}"),
            ChoiceForm::Catalog(c) => format!("catalog:{c}"),
            ChoiceForm::Report(c) => format!("report:{c}"),
            ChoiceForm::Policy(m) => format!("policy:{m}"),
            ChoiceForm::Register(c) => format!("register:{c}"),
        }
    }
}

/// Context of one choice request: which field of which form, with the form's current values.
#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceRequest {
    pub form: ChoiceForm,
    pub field: String,
    pub table: Option<String>,
    pub org: Option<Id>,
    pub date: Option<NaiveDate>,
    /// Header (documents), `data` (catalog items) or params (reports).
    pub values: Map<String, Value>,
    /// The current row when the field is in a table part.
    pub row: Option<Map<String, Value>>,
}

/// The form a choice is made for: the `choice` param of `doc.list`, `catalog.list`, `catalog.new`
/// and `meta.accounts`. This type is the single source: it is the schema of the param, the input is
/// checked by it, and [`ChoiceRequest::from_json`] reads it.
#[derive(Debug, Clone, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[schemars(
    title = "Звідки вибір",
    description = "Форма й поле, для якого вибирають значення: список фільтрується за залежними полями форми (договір — за контрагентом і організацією)"
)]
pub struct ChoiceContext {
    /// Форма: document:<вид документа>, catalog:<вид довідника>, report:<код звіту>, policy:<модуль> або register:<код регістру>
    #[schemars(example = "document:trade.sales_invoice")]
    pub form: String,
    /// Поле форми, яке заповнюють
    pub field: String,
    /// Таблична частина, якщо поле — у рядку
    #[serde(default)]
    pub table: Option<String>,
    /// Організація форми
    #[serde(default)]
    pub org: Option<Id>,
    /// Дата форми
    #[serde(default)]
    #[schemars(with = "Option<crate::usecase::refs::Date>")]
    pub date: Option<NaiveDate>,
    /// Значення полів форми (шапки) за їхніми кодами
    #[serde(default)]
    pub values: Option<Map<String, Value>>,
    /// Значення полів рядка таблиці
    #[serde(default)]
    pub row: Option<Map<String, Value>>,
}

impl crate::usecase::ParsedObject for ChoiceContext {}

impl ChoiceRequest {
    /// Reads the `choice` input of an RPC as [`ChoiceContext`] (errors at `choice.*`, 1001), then
    /// checks what the type cannot express: the form is one of the five kinds, and the form and the
    /// field are not blank.
    pub fn from_json(v: &Value) -> Result<Self> {
        Self::from_context(crate::usecase::read_object::<ChoiceContext>(v, "choice")?)
    }

    /// Builds a choice request from its context.
    pub fn from_context(c: ChoiceContext) -> Result<Self> {
        let mut errors = Vec::new();
        let blank = |path: &str, errors: &mut Vec<FieldError>| {
            errors.push(FieldError::new(path, format!("Не заповнено поле «{path}»")));
        };
        let form = c.form.trim();
        let parsed = ChoiceForm::parse(form);
        if form.is_empty() {
            blank("choice.form", &mut errors);
        } else if parsed.is_none() {
            errors.push(FieldError::new(
                "choice.form",
                format!(
                    "Поле «choice.form»: «{form}» — очікується «document:<тип>», «catalog:<тип>», «report:<код>», «policy:<модуль>» або «register:<код>»"
                ),
            ));
        }
        let field = c.field.trim().to_string();
        if field.is_empty() {
            blank("choice.field", &mut errors);
        }
        let Some(form) = parsed else {
            return Err(Error::Validation { messages: errors });
        };
        Error::check(errors)?;
        Ok(ChoiceRequest {
            form,
            field,
            table: c
                .table
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty()),
            org: c.org,
            date: c.date,
            // saturate: an optional parameter: no values means none
            values: c.values.unwrap_or_default(),
            row: c.row,
        })
    }
}

/// A condition applied to a list, shown as a chip above the picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChoiceApplied {
    /// `param` of the condition (`counterparty`, `$org`, `@employedOn`).
    pub param: String,
    /// «Контрагент», «Організація», «Працює на дату».
    pub label: String,
    /// Display text of the expected value(s): «ТОВ «Офіс-Центр»», «З постачальником або Інший».
    pub value: String,
    pub strict: bool,
    /// «не» condition (`not`).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub negate: bool,
}

/// Resolved conditions for a list (`catalog.list`, `doc.list`, `meta.accounts`).
///
/// Catalog targets: `org` → `org_id`, `data_in` / `data_not_in` → `json_extract(data, '$.f')`,
/// `ids` / `ids_not` → `id`, `is_group` → `is_group`. Document targets: `org`, `data_in` /
/// `data_not_in` over header fields, `ids`, `status`, `date_to`. A field missing in the stored
/// object compares as its `data_defaults` value (metadata default) when one is given.
#[derive(Debug, Clone, Default, PartialEq)]
// Independent conditions of a choice list (three of them tri-state), each from its own parameter.
pub struct ListConds {
    pub org: Option<Id>,
    pub data_in: IndexMap<String, Vec<Value>>,
    pub data_not_in: IndexMap<String, Vec<Value>>,
    /// Defaults of the target fields named in `data_in` / `data_not_in`
    /// (`COALESCE(json_extract(..), default)`).
    pub data_defaults: IndexMap<String, Value>,
    pub ids: Option<HashSet<Id>>,
    pub ids_not: HashSet<Id>,
    pub is_group: Option<bool>,
    /// Documents.
    pub status: Option<DocStatus>,
    pub date_to: Option<NaiveDate>,
    /// Accounts.
    pub account_prefixes: Vec<String>,
    /// Accounts under these prefixes are not offered (`$account` with `not`).
    pub account_prefixes_not: Vec<String>,
    pub leaf_only: bool,
    pub account_quantitative: Option<bool>,
    pub account_currency: Option<bool>,
    /// Kinds allowed for the first subconto of the account.
    pub account_subconto1: Option<Vec<String>>,
    /// Chips: `{param, label, value, strict}`.
    pub applied: Vec<ChoiceApplied>,
    /// Soft conditions were dropped (`choiceAll`).
    pub relaxed: bool,
    /// No value can satisfy the strict conditions (an empty expected list): the list is empty.
    pub nothing: bool,
    /// The document type the field refers to (`customer_return.sale` → `trade.sales_invoice`):
    /// `doc.list {choice}` keeps only it, regardless of the `types` the client sends.
    pub doc_type: Option<String>,
    /// Catalog type the field refers to: `catalog.list {type, choice}` of another type is an
    /// error ([`ListConds::check_catalog_type`]).
    pub catalog_type: Option<String>,
    /// The type within the subtyped catalog the field refers to (the own list of an analytic type
    /// of R, `analytic_object` of `user.t1`): `catalog.list {choice}` keeps only its items.
    pub catalog_subtype: Option<String>,
}

/// One change of `choice.links.calculate`: the new value (`null` if cleared) and its display text.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "ChoiceLinkChange")]
pub struct LinkChange {
    /// Path relative to `values` of the request: `counterparty`, `division`,
    /// `materials[1].item`.
    pub path: String,
    pub value: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repr: Option<String>,
}

/// Result of [`links`] (`choice.links.calculate`); notice paths are relative to `values` too.
#[derive(Debug, Clone, Default, PartialEq, Serialize, schemars::JsonSchema)]
#[schemars(rename = "ChoiceLinksCalculate")]
pub struct LinksResult {
    pub changes: Vec<LinkChange>,
    /// The notices from the platform notice catalogue about the fields that the links cleared or
    /// filled («Поле «Договір» очищено: …»).
    pub notices: crate::notice::Notices,
    /// The states of the fields that the links control, for the values after the changes (the
    /// standard `name` of an employee is read-only while an individual is chosen). The client
    /// overlays them on the states it has, path by path. Absent if no state changed.
    #[serde(
        rename = "fieldStates",
        default,
        skip_serializing_if = "IndexMap::is_empty"
    )]
    pub field_states: crate::field_states::FieldStates,
}

/// Evaluator of a module predicate: the ids of the target that satisfy it for `(org, arg, date)`.
/// `date` is the date of the form (the document date, today for a catalog item, `date` / `to` /
/// `on` of report params), or `None` if the form has none. It computes the set of candidates for a
/// picker list (`choice.list`, F4) over the catalog or the documents of the target. The check of
/// one value of a form ([`HoldsFn`]) never reads it.
pub type PredicateFn = fn(&ReadCtx<'_>, &Id, &Value, Option<NaiveDate>) -> Result<HashSet<Id>>;

/// Whether every check of one value ([`HoldsFn`]) is compared with the set ([`PredicateFn`]); a
/// mismatch with `holds(id) ⇔ id ∈ eval(…)` is an error. On in the runner of the accounting
/// scenarios ([`verify_predicates`]), off in the server and in the budget measurements (computing
/// the set is the scan the check avoids).
static VERIFY_PREDICATES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Turns on or off, for the process ([`VERIFY_PREDICATES`]), the comparison of every single-value
/// check of a choice predicate with its set. The runner of the accounting scenarios turns it on.
pub fn verify_predicates(on: bool) {
    VERIFY_PREDICATES.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether one value `id` of the target satisfies a module predicate for `(org, arg, date)`. This
/// is the check of a filled field of a form (`doc.get`, `doc.save`, the validation of the choice),
/// a bounded read of that one value: the state of this card, the head of this document, its own
/// entries, a page with a limit. The type gives no scan: the set of all candidates is
/// [`PredicateFn`], for the picker only. Both are the same predicate: `holds(id)` ⇔ `id ∈ eval(…)`
/// (the property test of each module says so).
pub type HoldsFn = fn(&dyn crate::InteractiveReads, &ChoiceHolds<'_>) -> Result<bool>;

/// What [`HoldsFn`] judges: one value `id` of the target for the organization `org` of the form,
/// the argument `arg` of the predicate and the date `on` of the form. The fields are named rather
/// than five positional ones because the organization and the value are both ids and must not be
/// swapped (`raw-id-params`).
#[derive(Debug, Clone, Copy)]
pub struct ChoiceHolds<'a> {
    /// The organization of the form.
    pub org: &'a Id,
    /// The argument of the predicate (a date, a period, a list).
    pub arg: &'a Value,
    /// The form date.
    pub on: Option<NaiveDate>,
    /// The value judged.
    pub id: &'a Id,
}

/// A predicate contributed by a module (the point `ChoicePredicates`), used as `@<code>` in
/// [`crate::meta::ChoiceParam::param`].
#[derive(Clone, Copy)]
pub struct ChoicePredicate {
    /// `employedOn` (used as `@employedOn`).
    pub code: &'static str,
    /// Catalog (or document) type of the target: `employee`.
    pub target: &'static str,
    /// The label for the chip and the message («Працює на дату»).
    pub label: &'static str,
    /// The ids of the target that satisfy the predicate for `arg` (a date, a period, a list) on the
    /// date of the form: the candidates of a picker.
    pub eval: PredicateFn,
    /// Whether one value satisfies the predicate: the bounded check of a filled field.
    pub holds: HoldsFn,
}

impl std::fmt::Debug for ChoicePredicate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChoicePredicate")
            .field("code", &self.code)
            .field("target", &self.target)
            .field("label", &self.label)
            .finish()
    }
}

/// A choice predicate that the core names over one of its own catalogs and that one module provides
/// (`uses`): `@employedOn` over the card `employee` of the core, evaluated by the personnel records
/// of payroll (the handle `EMPLOYED_ON` of the card).
///
/// A module refers to the predicate through this handle, not by its code, so it does not name the
/// provider. The conditions of [`CorePredicate::by_context`] and [`CorePredicate::by_field`] are
/// the same in the metadata as `ChoiceParam::context("@<code>", …)`, but in a build without the
/// provider they are inactive instead of an error of `build`: the field is not filtered, like a
/// field that the `field_choice` of the provider does not reach. The provider registers it with
/// [`CorePredicate::provide`]; the code, the target and the label are the core's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CorePredicate {
    /// `employedOn` (used as `@employedOn`).
    pub code: &'static str,
    /// The catalog of the core that the predicate selects from: `employee`.
    pub target: &'static str,
    /// The label for the chip and the message («Працює на дату»).
    pub label: &'static str,
}

impl CorePredicate {
    /// `@<code>`, the param of a condition.
    pub fn param(&self) -> String {
        format!("@{}", self.code)
    }

    /// The condition with the argument from the context of the form (the date, the month);
    /// inactive without the provider.
    pub fn by_context(&self, key: ChoiceContextKey) -> ChoiceParam {
        ChoiceParam::context(&self.param(), key).provider_optional()
    }

    /// The condition with the argument from the field `field` of the form; inactive without the
    /// provider.
    pub fn by_field(&self, field: impl AsRef<str>) -> ChoiceParam {
        ChoiceParam::field(&self.param(), field).provider_optional()
    }

    /// The predicate of the provider: the code, the target and the label of the core, the
    /// evaluation `eval` of the module (its contribution to the point `ChoicePredicates`).
    pub const fn provide(self, eval: PredicateFn, holds: HoldsFn) -> ChoicePredicate {
        ChoicePredicate {
            code: self.code,
            target: self.target,
            label: self.label,
            eval,
            holds,
        }
    }
}

// =============================================================================================
// Forms and scopes
// =============================================================================================

/// Fields of a form: header (document header, catalog `data`, report params) and tables.
#[derive(Clone, Copy)]
struct FormMeta<'a> {
    /// The code of the document type, catalog type or report (empty for a policy section and a
    /// register: they have no derived fields).
    code: &'a str,
    header: &'a [FieldMeta],
    tables: &'a [TableMeta],
    /// Catalog form of an `orgScoped` type: the organization is `data.org`.
    org_field: bool,
    kind: FormKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FormKind {
    Document,
    Catalog,
    Report,
    Policy,
    Register,
}

fn form_meta<'a>(app: &'a App, form: &ChoiceForm) -> Result<FormMeta<'a>> {
    let unknown = |what: &str, code: &str| {
        Error::field(
            "choice.form",
            format!("Параметр «choice.form»: невідомий {what} «{code}»"),
        )
    };
    Ok(match form {
        ChoiceForm::Document(t) => {
            let m = app
                .document_meta(t)
                .ok_or_else(|| unknown("тип документа", t))?;
            FormMeta {
                code: &m.code,
                header: &m.fields,
                tables: &m.tables,
                org_field: false,
                kind: FormKind::Document,
            }
        }
        ChoiceForm::Catalog(t) => {
            let m = app
                .catalog_meta(t)
                .ok_or_else(|| unknown("тип довідника", t))?;
            FormMeta {
                code: &m.code,
                header: &m.fields,
                tables: &m.tables,
                org_field: m.org_scoped,
                kind: FormKind::Catalog,
            }
        }
        ChoiceForm::Report(c) => {
            let m = app.report_meta(c).ok_or_else(|| unknown("звіт", c))?;
            FormMeta {
                code: &m.code,
                header: &m.params,
                tables: &[],
                org_field: true,
                kind: FormKind::Report,
            }
        }
        ChoiceForm::Policy(module) => FormMeta {
            code: "",
            header: app
                .policy_form(module)
                .ok_or_else(|| unknown("розділ облікової політики", module))?,
            tables: &[],
            org_field: false,
            kind: FormKind::Policy,
        },
        ChoiceForm::Register(code) => FormMeta {
            code: "",
            header: app
                .register_form(code)
                .ok_or_else(|| unknown("регістр відомостей", code))?,
            tables: &[],
            org_field: false,
            kind: FormKind::Register,
        },
    })
}

impl<'a> FormMeta<'a> {
    fn table(&self, name: &str) -> Option<&'a TableMeta> {
        self.tables.iter().find(|t| t.name == name)
    }
    fn field(&self, table: Option<&str>, name: &str) -> Option<&'a FieldMeta> {
        match table {
            None => self.header.iter().find(|f| f.name == name),
            Some(t) => self.row_fields(t)?.iter().find(|f| f.name == name),
        }
    }
    /// The fields of a row of `name`: a table part of a document or a card, or a table option of the
    /// accounting policy (a list of groups of options, whose parts are the columns).
    fn row_fields(&self, name: &str) -> Option<&'a [FieldMeta]> {
        if self.kind != FormKind::Policy {
            return self.table(name).map(|t| t.fields.as_slice());
        }
        self.header
            .iter()
            .find(|f| f.name == name && f.multiple && f.kind == FieldKind::Composite)
            .map(|f| f.parts.as_slice())
    }
}

/// Context of the form: organization, date, period.
#[derive(Debug, Clone, Copy, Default)]
struct Context {
    org: Option<Id>,
    date: Option<NaiveDate>,
    period: Option<Period>,
    /// The document the form is entered «на підставі» (a derived field may follow it).
    based_on: Option<Id>,
}

impl Context {
    fn of_document(doc: &Document) -> Self {
        let period = doc
            .header
            .get_period("period")
            // saturate(input): a damaged period of the context is no period (the field is checked when saved)
            .ok()
            .flatten()
            .unwrap_or_else(|| Period::of(doc.date));
        Context {
            org: Some(doc.org),
            date: Some(doc.date),
            period: Some(period),
            based_on: doc.based_on,
        }
    }

    /// Catalog item: `data.org` of an org-scoped type (else `fallback`), today.
    fn of_catalog(form: &FormMeta<'_>, data: &Row, fallback: Option<Id>, today: NaiveDate) -> Self {
        let org = if form.org_field {
            // saturate(input): a damaged organization of the context is none (the field is checked when saved)
            data.get_id("org").ok().flatten()
        } else {
            fallback
        };
        Context {
            org,
            date: Some(today),
            period: None,
            based_on: None,
        }
    }

    /// Report params: `org`, `date` / `to` / `on`, `period`.
    fn of_report(params: &Row, fallback_org: Option<Id>, fallback_date: Option<NaiveDate>) -> Self {
        let date = ["date", "to", "on"]
            .iter()
            // saturate(input): a damaged date of the context is no date (the fields are checked when saved)
            .find_map(|k| params.get_date(k).ok().flatten())
            .or(fallback_date);
        Context {
            // saturate(input): a damaged organization of the params is none (the field is checked when saved)
            org: params.get_id("org").ok().flatten().or(fallback_org),
            date,
            // saturate(input): a damaged period of the params is no period (the field is checked when saved)
            period: params.get_period("period").ok().flatten(),
            based_on: None,
        }
    }

    fn value(&self, key: ChoiceContextKey) -> Option<Value> {
        match key {
            ChoiceContextKey::Org => self.org.map(|o| Value::String(o.to_string())),
            ChoiceContextKey::Date => self.date.map(|d| Value::String(d.to_string())),
            ChoiceContextKey::Period => self.period.map(|p| Value::String(p.to_string())),
        }
    }
}

/// Values a condition reads: the row (when the field is in a table part), then the header.
#[derive(Clone, Copy)]
struct Scope<'a> {
    ctx: Context,
    header: &'a Row,
    row: Option<(&'a Row, &'a [FieldMeta])>,
    /// Fields of the list the field lives in (the table, or the header).
    fields: &'a [FieldMeta],
}

fn blank(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Bool(_) | Value::Number(_) | Value::Object(_) => false,
    }
}

/// JSON text of a value (ids, account codes): strings as is, others by JSON.
fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => v.to_string(),
    }
}

impl<'a> Scope<'a> {
    fn get(&self, name: &str) -> Option<&'a Value> {
        if let Some((row, fields)) = self.row
            && fields.iter().any(|f| f.name == name)
        {
            return row.get(name).filter(|v| !blank(v));
        }
        self.header.get(name).filter(|v| !blank(v))
    }

    /// `visibleWhen` / `ChoiceParam.when`: a [`crate::meta::Condition`] over the scope.
    fn holds(&self, c: &crate::meta::Condition) -> bool {
        c.holds(&|name: &str| self.get(name))
    }

    fn visible(&self, f: &FieldMeta) -> bool {
        f.visible_when.as_ref().is_none_or(|w| self.holds(w))
    }
}

// =============================================================================================
// Objects and caches
// =============================================================================================

enum Obj {
    Item(CatalogItem),
    Doc(Document),
}

impl Obj {
    fn attr(&self, name: &str) -> Option<&Value> {
        match self {
            Obj::Item(i) => i.data.get(name),
            Obj::Doc(d) => d.header.get(name),
        }
    }
    fn name(&self, ctx: &ReadCtx<'_>) -> String {
        match self {
            Obj::Item(i) => i.name.clone(),
            // saturate: a document that is gone shows no name in the choice
            Obj::Doc(d) => ctx.repr(&d.id.to_string()).unwrap_or_default(),
        }
    }
    fn deleted(&self) -> bool {
        match self {
            Obj::Item(i) => i.deletion_mark,
            Obj::Doc(d) => d.deletion_mark,
        }
    }
}

/// `(predicate code, organization, argument as JSON text, date of the form)`.
type PredKey = (String, Id, String, Option<NaiveDate>);

/// Per-call caches: objects, predicate results, the chart of accounts.
struct Cache<'a> {
    ctx: ReadCtx<'a>,
    objs: RefCell<HashMap<String, Option<Rc<Obj>>>>,
    preds: RefCell<HashMap<PredKey, Rc<HashSet<Id>>>>,
    holds: RefCell<HashMap<(PredKey, Id), bool>>,
    chart: OnceCell<Chart>,
    /// The facts about the analytic types of R read during the call (`None` if the code is not a
    /// type in the database).
    types: RefCell<HashMap<String, Option<TypeFacts>>>,
}

impl<'a> Cache<'a> {
    fn new(ctx: &ReadCtx<'a>) -> Self {
        Cache {
            ctx: *ctx,
            objs: RefCell::new(HashMap::new()),
            preds: RefCell::new(HashMap::new()),
            holds: RefCell::new(HashMap::new()),
            chart: OnceCell::new(),
            types: RefCell::new(HashMap::new()),
        }
    }

    fn app(&self) -> &'a App {
        self.ctx.app()
    }

    fn chart(&self) -> Result<&Chart> {
        if let Some(chart) = self.chart.get() {
            return Ok(chart);
        }
        let chart = self.ctx.chart()?;
        Ok(self.chart.get_or_init(|| chart))
    }

    /// The facts about the analytic type `code` of R (its card of «Види аналітики», read through
    /// the analytics port of the accounting core). `None` if the build has no port, the code is not
    /// that of a type, or there is no such card. Memoized for the call.
    fn type_facts(&self, code: &str) -> Result<Option<TypeFacts>> {
        if let Some(f) = self.types.borrow().get(code) {
            return Ok(f.clone());
        }
        let facts = match (
            crate::platform::analytics::resolve::port_of(self.app()),
            crate::platform::analytics::AnalyticTypeCode::parse(code),
        ) {
            (Some(port), Ok(ty)) => (port.type_facts)(&self.ctx, &ty)?,
            (None, _) | (_, Err(_)) => None,
        };
        self.types
            .borrow_mut()
            .insert(code.to_string(), facts.clone());
        Ok(facts)
    }

    /// The name of the kind `code` for the accountant: of a subconto kind, else of an analytic
    /// type of R («Проєкт»), else the code itself.
    fn kind_label(&self, code: &str) -> Result<String> {
        if let Some(sk) = self.app().subconto_kind(code) {
            return Ok(sk.label.clone());
        }
        Ok(match self.type_facts(code)? {
            Some(f) => f.name,
            None => code.to_string(),
        })
    }

    fn obj(&self, id: &str) -> Result<Option<Rc<Obj>>> {
        if let Some(o) = self.objs.borrow().get(id) {
            return Ok(o.clone());
        }
        let found = match Id::parse(id) {
            // saturate: a value that is not an id is not found
            Err(_) => None,
            Ok(parsed) => match self.ctx.catalog_item_opt(&parsed)? {
                Some(item) => Some(Rc::new(Obj::Item(item))),
                None => self
                    .ctx
                    .document_opt(&parsed)?
                    .map(|d| Rc::new(Obj::Doc(d))),
            },
        };
        self.objs.borrow_mut().insert(id.to_string(), found.clone());
        Ok(found)
    }

    fn repr(&self, id: &str) -> String {
        match self.obj(id) {
            Ok(Some(o)) => o.name(&self.ctx),
            _ => id.to_string(),
        }
    }

    fn predicate(
        &self,
        code: &str,
        org: Id,
        arg: &Value,
        date: Option<NaiveDate>,
    ) -> Result<Rc<HashSet<Id>>> {
        let key = (code.to_string(), org, arg.to_string(), date);
        if let Some(v) = self.preds.borrow().get(&key) {
            return Ok(v.clone());
        }
        let p = self.app().choice_predicate(code).ok_or_else(|| {
            Error::internal(format!("предикат вибору «@{code}» не зареєстровано"))
        })?;
        let ids = Rc::new(
            self.app()
                .eval_choice_predicate(p, &self.ctx, &org, arg, date)?,
        );
        self.preds.borrow_mut().insert(key, ids.clone());
        Ok(ids)
    }

    /// Whether the value `id` satisfies the predicate `@code` ([`ChoicePredicate::holds`]): a
    /// bounded read of that one value, memoized for the call.
    fn holds(&self, code: &str, q: &ChoiceHolds<'_>) -> Result<bool> {
        let ChoiceHolds { org, arg, on, id } = *q;
        let key = ((code.to_string(), *org, arg.to_string(), on), *id);
        if let Some(v) = self.holds.borrow().get(&key) {
            return Ok(*v);
        }
        let p = self.app().choice_predicate(code).ok_or_else(|| {
            Error::internal(format!("предикат вибору «@{code}» не зареєстровано"))
        })?;
        let ok = self.app().holds_choice_predicate(p, &self.ctx, q)?;
        if VERIFY_PREDICATES.load(std::sync::atomic::Ordering::Relaxed) {
            let in_set = self.predicate(code, *org, arg, on)?.contains(id);
            if in_set != ok {
                return Err(Error::internal(format!(
                    "предикат вибору «@{code}»: перевірка одного значення ({ok}) не збігається з множиною ({in_set}) для {id}, аргумент {arg}, дата {on:?}"
                )));
            }
        }
        self.holds.borrow_mut().insert(key, ok);
        Ok(ok)
    }

    /// Currency code of an object (`UAH` when blank); the code of a currency item is its own.
    fn currency_code(&self, obj: &Obj) -> Result<String> {
        if let Obj::Item(i) = obj
            && i.catalog_type == "currency"
        {
            return Ok(i.code.clone());
        }
        match obj.attr("currency").filter(|v| !blank(v)) {
            None => Ok(crate::platform::ledger::info::UAH.to_string()),
            Some(v) => Ok(match self.obj(&text(v))? {
                Some(c) => match c.as_ref() {
                    Obj::Item(i) => i.code.clone(),
                    Obj::Doc(_) => text(v),
                },
                None => text(v),
            }),
        }
    }
}

// =============================================================================================
// Targets
// =============================================================================================

/// What the values of a field are.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    /// Items of a catalog, or, for a subtyped catalog, of one type within it (the values of the own
    /// list of an analytic type of R: `analytic_object` of the subtype `user.t1`).
    Catalog {
        catalog: String,
        subtype: Option<String>,
    },
    /// Documents (of a type, or any).
    Document(Option<String>),
    Account,
    /// Not determined yet (subconto with a blank account) or not a reference.
    Unknown,
    /// The account has no subconto at this position: no value fits.
    None,
}

/// The subconto kind of a subconto field: `None` if the account is blank (nothing to check yet);
/// `Some(None)` if the account has no subconto at that position.
fn subconto_kind(
    cache: &Cache<'_>,
    f: &FieldMeta,
    scope: &Scope<'_>,
) -> Result<Option<Option<String>>> {
    let Some(sub) = &f.subconto_of else {
        return Ok(None);
    };
    let Some(acc) = scope.get(&sub.account_field) else {
        return Ok(None);
    };
    let chart = cache.chart()?;
    Ok(Some(chart.get(text(acc).trim()).and_then(|a| {
        a.subconto.get(usize::from(sub.index.max(1)) - 1).cloned()
    })))
}

/// What the values of the kind `kind` are: the catalog (or the documents) of a subconto kind, or
/// else the values of an analytic type of R («Картка аналітики» of a type of R), that is, the items
/// of its catalog or of its own list (`analytic_object` in the type's subtype). `Target::None`: no
/// kind, or a kind that has no values.
fn kind_target(cache: &Cache<'_>, kind: Option<&str>) -> Result<Target> {
    let Some(k) = kind else {
        return Ok(Target::None);
    };
    if let Some(sk) = cache.app().subconto_kind(k) {
        return Ok(match &sk.ref_type {
            Some(t) => Target::catalog(t),
            None => Target::Document(None),
        });
    }
    let Some(port) = crate::platform::analytics::resolve::port_of(cache.app()) else {
        return Ok(Target::None);
    };
    Ok(match cache.type_facts(k)? {
        None => Target::None,
        Some(facts) => Target::Catalog {
            catalog: facts.values_catalog(port).to_string(),
            subtype: facts.catalog.is_none().then(|| k.to_string()),
        },
    })
}

fn target_of(cache: &Cache<'_>, f: &FieldMeta, scope: &Scope<'_>) -> Result<Target> {
    if f.kind == FieldKind::Account {
        return Ok(Target::Account);
    }
    if f.kind != FieldKind::Ref {
        return Ok(Target::Unknown);
    }
    if f.subconto_of.is_some() {
        return Ok(match subconto_kind(cache, f, scope)? {
            None => Target::Unknown,
            Some(k) => kind_target(cache, k.as_deref())?,
        });
    }
    if let Some(kind_field) = &f.ref_type_of {
        return Ok(match scope.get(kind_field) {
            None => Target::Unknown,
            Some(k) => kind_target(cache, Some(&text(k)))?,
        });
    }
    let Some(t) = f.ref_type.as_deref() else {
        return Ok(Target::Unknown);
    };
    if f.ref_kind == Some(RefKind::Document) || t == "document" {
        return Ok(Target::Document((t != "document").then(|| t.to_string())));
    }
    Ok(Target::catalog(t))
}

impl Target {
    /// The items of the catalog `t` (any type within it).
    fn catalog(t: &str) -> Self {
        Target::Catalog {
            catalog: t.to_string(),
            subtype: None,
        }
    }

    /// Metadata of a data field (catalog) or header field (document) of the target.
    fn field<'a>(&self, app: &'a App, name: &str) -> Option<&'a FieldMeta> {
        match self {
            Target::Catalog { catalog, .. } => app
                .catalog_meta(catalog)?
                .fields
                .iter()
                .find(|f| f.name == name),
            Target::Document(Some(t)) => app.document_meta(t)?.header_field(name),
            Target::Document(None) | Target::Account | Target::Unknown | Target::None => None,
        }
    }
    fn org_scoped(&self, app: &App) -> bool {
        match self {
            Target::Catalog { catalog, .. } => {
                app.catalog_meta(catalog).is_some_and(|m| m.org_scoped)
            }
            Target::Document(_) => true,
            Target::Account | Target::Unknown | Target::None => false,
        }
    }
    fn hierarchical(&self, app: &App) -> bool {
        match self {
            Target::Catalog { catalog, .. } => {
                app.catalog_meta(catalog).is_some_and(|m| m.hierarchical)
            }
            Target::Document(_) | Target::Account | Target::Unknown | Target::None => false,
        }
    }
}

// =============================================================================================
// Lists
// =============================================================================================

fn intersect_values(a: &[Value], b: &[Value]) -> Vec<Value> {
    a.iter()
        .filter(|x| b.iter().any(|y| text(x) == text(y)))
        .cloned()
        .collect()
}

fn intersect_prefixes(a: &[String], b: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in a.iter().chain(b) {
        let in_a = a.iter().any(|x| p.starts_with(x.as_str()));
        let in_b = b.iter().any(|x| p.starts_with(x.as_str()));
        if in_a && in_b && !out.contains(p) {
            out.push(p.clone());
        }
    }
    out
}

impl ListConds {
    fn restrict_ids(&mut self, ids: &HashSet<Id>) {
        self.ids = Some(match self.ids.take() {
            None => ids.clone(),
            Some(old) => old.intersection(ids).copied().collect(),
        });
    }

    fn add(&mut self, cache: &Cache<'_>, target: &Target, c: &Cond<'_>) -> Result<()> {
        let negate = c.param.negate;
        match &c.kind {
            CondKind::Org(o) => match self.org {
                Some(old) if old != *o => self.nothing = true,
                _ => self.org = Some(*o),
            },
            CondKind::IsGroup(b) => self.is_group = Some(*b != negate),
            CondKind::Ids(ids) => {
                if negate {
                    self.ids_not.extend(ids.iter().copied());
                } else {
                    self.restrict_ids(ids);
                }
            }
            CondKind::Pred {
                code,
                org,
                arg,
                date,
            } => {
                // The candidates of a picker: the set of the predicate.
                let ids = cache.predicate(code, *org, arg, *date)?;
                if negate {
                    self.ids_not.extend(ids.iter().copied());
                } else {
                    self.restrict_ids(&ids);
                }
            }
            CondKind::Data {
                field,
                values,
                default,
            } => {
                if let Some(d) = default {
                    self.data_defaults.insert(field.clone(), d.clone());
                }
                if negate {
                    let e = self.data_not_in.entry(field.clone()).or_default();
                    for v in values {
                        if !e.iter().any(|x| text(x) == text(v)) {
                            e.push(v.clone());
                        }
                    }
                } else {
                    let merged = match self.data_in.get(field) {
                        Some(old) => intersect_values(old, values),
                        None => values.clone(),
                    };
                    if merged.is_empty() {
                        self.nothing = true;
                    }
                    self.data_in.insert(field.clone(), merged);
                }
            }
            CondKind::CurrencyCode(codes) => {
                // Not expressible over `data`: resolved to the ids of the matching items.
                if let Target::Catalog { catalog, .. } = target {
                    let mut ids = HashSet::new();
                    for item in cache.ctx.catalog_items(catalog, self.org.as_ref())? {
                        let code = cache.currency_code(&Obj::Item(item.clone()))?;
                        if codes.contains(&code) != negate {
                            ids.insert(item.id);
                        }
                    }
                    self.restrict_ids(&ids);
                }
            }
            CondKind::Status(st) => {
                if st.len() == 1 && !negate {
                    self.status = Some(st[0]);
                }
            }
            CondKind::DateBefore(d) => {
                // saturate: without an earlier bound, the bound of the condition applies
                self.date_to = Some(self.date_to.map_or(*d, |old| old.min(*d)));
            }
            CondKind::Prefix(ps) => {
                if negate {
                    self.account_prefixes_not.extend(ps.iter().cloned());
                } else {
                    self.restrict_prefixes(ps);
                }
            }
            CondKind::Leaf(b) => self.leaf_only = *b != negate,
            CondKind::Quantitative(b) => self.account_quantitative = Some(*b != negate),
            CondKind::CurrencyAccount(b) => self.account_currency = Some(*b != negate),
            CondKind::Subconto1(k) => self.account_subconto1 = Some(k.clone()),
            CondKind::Type(Target::None, _) => self.nothing = true,
            CondKind::Type(..) => {}
        }
        if c.chip {
            self.applied.push(ChoiceApplied {
                param: c.param.param.clone(),
                label: c.label.clone(),
                value: c.expected.clone(),
                strict: c.strict,
                negate,
            });
        }
        Ok(())
    }

    /// Narrows the accounts to the prefixes `ps` (`$account`, or `prefixes` of `meta.accounts` on
    /// top of the field's conditions) by intersecting them with the prefixes already set. If none
    /// are left, nothing can be chosen.
    pub fn restrict_prefixes(&mut self, ps: &[String]) {
        if self.account_prefixes.is_empty() {
            self.account_prefixes = ps.to_vec();
        } else {
            self.account_prefixes = intersect_prefixes(&self.account_prefixes, ps);
            if self.account_prefixes.is_empty() {
                self.nothing = true;
            }
        }
    }

    /// `catalog.list {type, choice}`: the list must be of the catalog the field refers to,
    /// otherwise the conditions of another catalog would be applied to it (1001 at
    /// `choice.field`).
    pub fn check_catalog_type(&self, app: &App, list_type: &str) -> Result<()> {
        let label = |t: &str| {
            app.catalog_meta(t)
                .map_or_else(|| t.to_string(), |m| m.label_plural.clone())
        };
        match &self.catalog_type {
            Some(t) if t != list_type => Err(Error::field(
                "choice.field",
                format!(
                    "Поле «Контекст вибору»: значення поля обирають з довідника «{}», а список запитано з довідника «{}»",
                    label(t),
                    label(list_type)
                ),
            )),
            _ => Ok(()),
        }
    }

    /// Whether an account passes the account conditions (for `meta.accounts`).
    pub fn account_matches(&self, account: &crate::platform::ledger::accounts::Account) -> bool {
        (self.account_prefixes.is_empty()
            || self
                .account_prefixes
                .iter()
                .any(|p| account.code.starts_with(p.as_str())))
            && !self
                .account_prefixes_not
                .iter()
                .any(|p| account.code.starts_with(p.as_str()))
            && self
                .account_quantitative
                .is_none_or(|q| account.quantitative == q)
            && self.account_currency.is_none_or(|c| account.currency == c)
            && self
                .account_subconto1
                .as_ref()
                .is_none_or(|k| account.subconto.first().is_some_and(|s| k.contains(s)))
    }
}

/// Header and row of a request, with the field list the field lives in.
fn request_scope<'a>(
    app: &App,
    form: &FormMeta<'a>,
    req: &'a ChoiceRequest,
    empty: &'a Row,
    address: &'a Row,
) -> Result<(Scope<'a>, &'a FieldMeta)> {
    let table = req.table.as_deref();
    // A part of a cost address belongs to its own form: the parts, over the address of the row or
    // header.
    let part = match table {
        Some(t) => form
            .table(t)
            .and_then(|tm| address_part(&tm.fields, &req.field)),
        None => address_part(form.header, &req.field),
    };
    let f = part
        .map(|(_, p)| p)
        .or_else(|| form.field(table, &req.field))
        .ok_or_else(|| {
            Error::field(
                "choice.field",
                format!(
                    "Параметр «choice.field»: поле «{}» не знайдено у формі «{}»",
                    match table {
                        Some(t) => format!("{t}.{}", req.field),
                        None => req.field.clone(),
                    },
                    req.form.code()
                ),
            )
        })?;
    let ctx = match form.kind {
        FormKind::Document => Context {
            org: req.org,
            date: req.date,
            period: req
                .values
                .get_period("period")
                // saturate(input): a damaged period of the header is no period (the field is checked when saved)
                .ok()
                .flatten()
                .or(req.date.map(Period::of)),
            // The links of a form (`choice.links.calculate`) do not know the base document; the
            // recalculation of the document that follows does.
            based_on: None,
        },
        FormKind::Catalog => {
            let mut c = Context::of_catalog(form, &req.values, req.org, app.today());
            if c.org.is_none() {
                c.org = req.org;
            }
            c
        }
        FormKind::Report => Context::of_report(&req.values, req.org, req.date),
        // A record from a date: the organization and the date of the record.
        FormKind::Policy | FormKind::Register => Context {
            org: req.org,
            date: req.date.or(Some(app.today())),
            period: req.date.map(Period::of),
            based_on: None,
        },
    };
    let row = match (part, table) {
        (Some((a, _)), _) => Some((address, a.parts.as_slice())),
        (None, Some(t)) => form
            .row_fields(t)
            // saturate: a request of a header field has no row (the empty one)
            .map(|fields| (req.row.as_ref().unwrap_or(empty), fields)),
        (None, None) => None,
    };
    let fields = match row {
        Some((_, fs)) => fs,
        None => form.header,
    };
    Ok((
        Scope {
            ctx,
            header: &req.values,
            row,
            fields,
        },
        f,
    ))
}

/// The resolved conditions of the field of `req` for a list; `include_soft = false` drops the soft
/// ones (`choiceAll`) and sets `relaxed` if there were any.
pub fn list_conds(
    ctx: &dyn crate::InteractiveReads,
    req: &ChoiceRequest,
    include_soft: bool,
) -> Result<ListConds> {
    let ctx = crate::platform::api::interactive::platform_reads(ctx);
    let app = ctx.app();
    let form = form_meta(app, &req.form)?;
    let empty = Row::new();
    // A part of a cost address (`expense.analytics.expense_item`) chooses over the address.
    let flat = match req.table.as_deref() {
        Some(t) => form
            .table(t)
            .and_then(|tm| address_part(&tm.fields, &req.field))
            // saturate: a request without its row chooses in a new, empty row of the table
            .map(|(a, _)| address_row(&a.name, req.row.as_ref().unwrap_or(&empty))),
        None => {
            address_part(form.header, &req.field).map(|(a, _)| address_row(&a.name, &req.values))
        }
    };
    // saturate: a field outside a cost address has no values of an address to choose over
    let flat = flat.unwrap_or_default();
    let (scope, f) = request_scope(app, &form, req, &empty, &flat)?;
    let cache = Cache::new(ctx);
    let (target, conds, relaxed) = resolve(&cache, f, &scope, include_soft)?;
    let mut out = ListConds {
        relaxed,
        ..ListConds::default()
    };
    match &target {
        Target::Document(Some(t)) => out.doc_type = Some(t.clone()),
        Target::Catalog { catalog, subtype } => {
            out.catalog_type = Some(catalog.clone());
            out.catalog_subtype = subtype.clone();
        }
        Target::Document(None) | Target::Account | Target::Unknown | Target::None => {}
    }
    for c in &conds {
        out.add(&cache, &target, c)?;
    }
    Ok(out)
}
