//! `doc.movements.get {id}` — the GL entries and register movements of a document. An entry whose
//! amount comes from a calculated number names that number's subject (`explains`) if the current
//! version of the document explains it.

use std::collections::{BTreeSet, HashMap};

use chrono::NaiveDate;
use kernel::{Amount, Qty};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Map, Value, json};

use super::DocIdInput;
use crate::error::Result;
use crate::platform::analytics::side::{SideAnalytics, side_values};
use crate::platform::ledger::accounts::Chart;
use crate::platform::ledger::gl::StoredGlEntry;
use crate::platform::ledger::registers::{DimDef, RegisterDef, ResourceDef, StoredMovement};
use crate::platform::typed::Account;
use crate::usecase::Query;

/// A GL entry of a document with the names of its accounts and subconto.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocGlRow {
    pub line_no: i64,
    /// The part of the posting that made the entry: `primary` or the code of a calculator.
    #[serde(rename = "source")]
    pub part: String,
    /// «Джерело» for the accountant: «Документ», a calculator («Мінімальна база ПДВ»),
    /// «Курсова різниця».
    // the label: `crate::App::document_source_label`
    pub source_label: String,
    pub date: NaiveDate,
    #[schemars(with = "crate::usecase::refs::Account")]
    pub dr: String,
    #[serde(rename = "dr$")]
    pub dr_repr: String,
    /// The debit subconto (ids or codes), up to three.
    pub dr_sub: Vec<String>,
    #[serde(rename = "drSub$")]
    pub dr_sub_repr: Vec<String>,
    #[schemars(with = "crate::usecase::refs::Account")]
    pub cr: String,
    #[serde(rename = "cr$")]
    pub cr_repr: String,
    pub cr_sub: Vec<String>,
    #[serde(rename = "crSub$")]
    pub cr_sub_repr: Vec<String>,
    pub amount: Amount,
    pub content: String,
    /// The quantity, for a quantitative account.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qty: Option<Qty>,
    /// The quantity written off the credit when it differs from that of the debit, which `qty`
    /// then is: 4 kg of a part for 2 kits. Absent when `qty` says it all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cr_qty: Option<Qty>,
    /// The unit of `qty`; only with `crQty`, whose unit may be another one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qty_unit: Option<String>,
    /// The unit of `crQty`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cr_qty_unit: Option<String>,
    /// The amount in the currency of a currency account.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cur_amount: Option<kernel::CurAmount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<Option<String>>,
    /// The cell the amount came from, as an explanation subject (`total:toPay`,
    /// `field:taxes/3/pdfo`). Set only when the current version explains the cell and the build
    /// presents explanations (the port `explain::Explanations`); the entries of one subject add up
    /// to the cell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub explains: Option<String>,
    /// The function account (23 / 91–94) of an expense the core wrote on class 8 instead: the
    /// closing writes it off there. Absent on an ordinary entry.
    // `GlEntry::origin`: the account the writer named
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<crate::usecase::refs::Account>")]
    pub origin: Option<String>,
    /// The name of the `origin` account.
    #[serde(rename = "origin$", skip_serializing_if = "Option::is_none")]
    pub origin_repr: Option<String>,
    // The analytics R of each side (`SideAnalytics`, one schema), absent when a side has none;
    // `originAnalytics` belongs to the function account `origin` (class 8).
    #[serde(skip_serializing_if = "SideAnalytics::is_empty")]
    pub dr_analytics: SideAnalytics,
    #[serde(skip_serializing_if = "SideAnalytics::is_empty")]
    pub cr_analytics: SideAnalytics,
    #[serde(skip_serializing_if = "SideAnalytics::is_empty")]
    pub origin_analytics: SideAnalytics,
}

/// A register movement.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocMovementRow {
    /// The register's dimensions and resources by name (the register's `dims` and `resources`),
    /// with the display text of a reference or code dimension in `<dim>$`. A reference dimension
    /// that gives a resource its currency (`currencyOf: "contract"`) also has the currency code of
    /// its object in `<dim>$currency` (`"USD"`; absent when there is no currency, that is, for
    /// hryvnia). A dimension of any catalog (`refType` «catalog», such as `cash.account`, a bank
    /// account or a cash desk) has the catalog type of its item in `<dim>$type` (`"bank_account"`;
    /// absent when the item no longer exists), so the item's card can be opened.
    #[serde(flatten)]
    pub values: Map<String, Value>,
    pub line_no: i64,
    /// The part of the posting that made the movement, as in `gl`.
    #[serde(rename = "source")]
    pub part: String,
    /// «Джерело» for the accountant, as in `gl`.
    pub source_label: String,
    /// `1`: income, `-1`: expense of a balance register.
    pub sign: i8,
    pub date: NaiveDate,
}

/// The movements of a document in one register.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct DocRegisterMovements {
    pub register: String,
    pub label: String,
    pub dims: Vec<DimDef>,
    pub resources: Vec<ResourceDef>,
    pub rows: Vec<DocMovementRow>,
}

/// The line «Разом» under the GL entries: the client shows it, it does not add them up.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GlTotal {
    /// Σ `amount` of every entry.
    pub amount: Amount,
    /// Σ `qty`; absent if there is no quantitative entry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qty: Option<Qty>,
    /// Σ `curAmount` of entries in one currency; absent if no entry has a currency or there are
    /// several currencies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cur_amount: Option<kernel::CurAmount>,
    /// The currency of `curAmount`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
}

impl GlTotal {
    /// The total of `rows`.
    pub fn of(rows: &[DocGlRow]) -> GlTotal {
        let qty = rows.iter().filter_map(|r| r.qty).reduce(|a, b| a + b);
        // The currency of every entry with a currency amount; an entry with an unknown currency
        // counts as one more currency, so its amount is not added to another.
        let currencies: std::collections::BTreeSet<Option<&str>> = rows
            .iter()
            .filter(|r| r.cur_amount.is_some())
            .map(|r| r.currency.as_ref().and_then(|c| c.as_deref()))
            .collect();
        let (cur_amount, currency) = match currencies.iter().next() {
            Some(Some(code)) if currencies.len() == 1 => {
                let curs: Vec<kernel::CurAmount> =
                    rows.iter().filter_map(|r| r.cur_amount).collect();
                (
                    curs.first().map(|first| {
                        kernel::CurAmount::new(
                            curs.iter().map(|c| c.amount()).sum(),
                            first.currency(),
                        )
                    }),
                    Some((*code).to_string()),
                )
            }
            Some(_) | None => (None, None),
        };
        GlTotal {
            amount: rows.iter().map(|r| r.amount).sum(),
            qty,
            cur_amount,
            currency,
        }
    }
}

/// The GL entries and register movements of a document.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DocMovementsOutput {
    pub gl: Vec<DocGlRow>,
    pub gl_total: GlTotal,
    /// Only the registers the document moves, in the order of `meta.registers`, without those that
    /// are not for the organization (the expenses of an entrepreneur for a legal entity).
    pub registers: Vec<DocRegisterMovements>,
    /// «Хто записав»: the modules, with their versions, that wrote the document's entries,
    /// movements and records, ordered by code. The author of a write is the module of the type, of
    /// a calculator, of a closing step or of an extension.
    pub authors: Vec<crate::platform::ledger::writer::author::ModuleRef>,
}

pub struct DocMovementsGet;

impl Query for DocMovementsGet {
    const NAME: &'static str = "doc.movements.get";
    /// `READ` of the document's type.
    const ACCESS: crate::usecase::Access = crate::usecase::Access::document(
        crate::platform::access::DocAction::Read,
        crate::usecase::Target::Id("id"),
    );
    const DESCRIPTION: &'static str = "Проводки й рухи регістрів документа";
    const LABELS: &'static [(&'static str, &'static str)] = super::LABELS;
    type Speed = crate::usecase::Fast;
    type Input = DocIdInput;
    type Output = DocMovementsOutput;

    fn result_schema() -> Option<Value> {
        crate::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: DocIdInput,
        ctx: &dyn crate::InteractiveReads,
    ) -> Result<DocMovementsOutput> {
        let id = *input.id;
        let doc = ctx.document(&id)?;
        let explained = explained_subjects(ctx, &doc)?;
        let mut run = Presenter {
            ctx,
            names: ctx.names(),
            chart: ctx.chart()?,
            explained,
            currencies: HashMap::new(),
            catalog_types: HashMap::new(),
        };
        let gl: Vec<DocGlRow> = ctx
            .recorder_entries(&id)?
            .iter()
            .map(|e| run.entry(e))
            .collect::<Result<_>>()?;

        let movements = ctx.recorder_movements(&id)?;
        let profile = ctx.profile_facts(&doc.org, doc.date)?;
        let mut registers: Vec<DocRegisterMovements> = Vec::new();
        for def in ctx.app().register_defs() {
            // The movements that say nothing to the organization of the document are not shown.
            let Some(label) = def.label_for(profile.as_deref()) else {
                continue;
            };
            let rows: Vec<DocMovementRow> = movements
                .iter()
                .filter(|m| m.register == def.code)
                .map(|m| run.movement(def, m))
                .collect::<Result<_>>()?;
            if !rows.is_empty() {
                registers.push(DocRegisterMovements {
                    register: def.code.clone(),
                    label: label.to_string(),
                    dims: def.dims.clone(),
                    resources: def.resources.clone(),
                    rows,
                });
            }
        }
        let authors = ctx.recorder_authors(&id)?;
        Ok(DocMovementsOutput {
            gl_total: GlTotal::of(&gl),
            gl,
            registers,
            authors,
        })
    }
}

/// The subjects the current version of the document explains: an entry names its cell (`explains`)
/// only if the cell has an explanation (like the form marks, `fieldStates.explained`) and the build
/// presents explanations (the port `explain::Explanations`).
fn explained_subjects(
    ctx: &dyn crate::InteractiveReads,
    doc: &crate::document::Document,
) -> Result<BTreeSet<String>> {
    if ctx
        .port::<dyn crate::platform::explain::Explanations>()
        .is_none()
    {
        return Ok(BTreeSet::new());
    }
    let Some(set) = ctx.explanation_set(&doc.id, doc.version)? else {
        return Ok(BTreeSet::new());
    };
    Ok(ctx
        .explanation_items(&set)?
        .into_iter()
        .map(|i| i.subject)
        .collect())
}

/// Presents the entries and the movements of one document; what it has read of the objects is kept
/// for its next rows.
struct Presenter<'a> {
    ctx: &'a dyn crate::InteractiveReads,
    names: crate::catalog::Names<'a>,
    chart: Chart,
    explained: BTreeSet<String>,
    currencies: HashMap<String, Option<String>>,
    catalog_types: HashMap<String, Option<String>>,
}

impl Presenter<'_> {
    fn entry(&self, e: &StoredGlEntry) -> Result<DocGlRow> {
        let ctx = self.ctx;
        let subs = |s: &[Option<String>; 3]| -> (Vec<String>, Vec<String>) {
            let ids = s.iter().flatten().cloned().collect();
            let reprs = s.iter().flatten().map(|v| self.names.get(v)).collect();
            (ids, reprs)
        };
        let (dr_ids, dr_names) = subs(&e.entry.dr_sub);
        let (cr_ids, cr_names) = subs(&e.entry.cr_sub);
        let cur = e.entry.dr_cur.or(e.entry.cr_cur);
        let cr_qty = e.entry.credit_qty_apart();
        let unit = |subs| cr_qty.and_then(|_| self.names.unit_of(subs));
        let (qty_unit, cr_qty_unit) = (unit(&e.entry.dr_sub), unit(&e.entry.cr_sub));
        Ok(DocGlRow {
            cr_qty,
            qty_unit,
            cr_qty_unit,
            dr_analytics: side_values(ctx, e.entry.dr_carrier.as_ref(), e.entry.dr_dims.as_ref())?,
            cr_analytics: side_values(ctx, e.entry.cr_carrier.as_ref(), e.entry.cr_dims.as_ref())?,
            origin_analytics: match &e.entry.origin {
                Some(o) => side_values(ctx, o.carrier.as_ref(), o.dims.as_ref())?,
                None => SideAnalytics::default(),
            },
            line_no: e.line_no,
            part: e.source.to_string(),
            source_label: ctx.app().document_source_label(&e.source),
            date: e.moment.date,
            dr_repr: self.account_name(&e.entry.dr),
            dr: e.entry.dr.to_string(),
            dr_sub: dr_ids,
            dr_sub_repr: dr_names,
            cr_repr: self.account_name(&e.entry.cr),
            cr: e.entry.cr.to_string(),
            cr_sub: cr_ids,
            cr_sub_repr: cr_names,
            amount: e.entry.amount,
            content: e.entry.content.clone(),
            qty: e.entry.dr_qty.or(e.entry.cr_qty),
            cur_amount: cur,
            currency: cur.map(|c| Some(c.currency().to_string())),
            explains: e
                .entry
                .explains
                .clone()
                .filter(|s| self.explained.contains(s)),
            origin: e.entry.origin.as_ref().map(|o| o.account.to_string()),
            origin_repr: e
                .entry
                .origin
                .as_ref()
                .and_then(|o| self.chart.get(&o.account))
                .map(|a| a.name.clone()),
        })
    }

    /// The name of an account.
    fn account_name(&self, account: &Account) -> String {
        self.chart
            .get(account)
            .map(|a| a.name.clone())
            // saturate: an account the chart does not have shows no name (the code stays)
            .unwrap_or_default()
    }

    fn movement(&mut self, def: &RegisterDef, m: &StoredMovement) -> Result<DocMovementRow> {
        let mut v = match m.row.to_json() {
            Value::Object(values) => values,
            Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Array(_) => Map::new(),
        };
        for d in &def.dims {
            let Some(val) = m.row.dim(&d.name) else {
                continue;
            };
            if d.is_any_catalog()
                && let Some(ty) = self.catalog_type(val)?
            {
                v.insert(format!("{}$type", d.name), json!(ty));
            }
            if d.ref_type.is_some() {
                v.insert(format!("{}$", d.name), json!(self.names.get(val)));
            } else if d.values.is_some() {
                // The label of a code (`OUT` «Податкові зобов'язання»).
                v.insert(format!("{}$", d.name), json!(d.value_label(val)));
            }
        }
        for d in currency_dims(def) {
            let Some(val) = m.row.dim(&d.name) else {
                continue;
            };
            if let Some(code) = self.currency_code(d, val)? {
                v.insert(format!("{}$currency", d.name), json!(code));
            }
        }
        Ok(DocMovementRow {
            values: v,
            line_no: m.line_no,
            part: m.source.to_string(),
            source_label: self.ctx.app().document_source_label(&m.source),
            sign: m.sign,
            date: m.moment.date,
        })
    }

    fn catalog_type(&mut self, id: &str) -> Result<Option<String>> {
        if let Some(ty) = self.catalog_types.get(id) {
            return Ok(ty.clone());
        }
        let ty = catalog_type_of(self.ctx, id)?;
        self.catalog_types.insert(id.to_string(), ty.clone());
        Ok(ty)
    }

    fn currency_code(&mut self, dim: &DimDef, id: &str) -> Result<Option<String>> {
        if let Some(code) = self.currencies.get(id) {
            return Ok(code.clone());
        }
        let code = currency_code_of(self.ctx, dim, id)?;
        self.currencies.insert(id.to_string(), code.clone());
        Ok(code)
    }
}

/// The reference dimensions that give the currency of a resource.
fn currency_dims(def: &RegisterDef) -> impl Iterator<Item = &DimDef> {
    def.dims
        .iter()
        .filter(|d| d.ref_type.is_some())
        .filter(move |d| {
            def.resources
                .iter()
                .any(|r| r.currency_of.as_deref() == Some(d.name.as_str()))
        })
}

/// The catalog type of the item `id` in a dimension of any catalog; `None` if it is not an id or
/// the item no longer exists.
fn catalog_type_of(ctx: &dyn crate::InteractiveReads, id: &str) -> Result<Option<String>> {
    let Ok(id) = kernel::Id::parse(id) else {
        return Ok(None);
    };
    Ok(ctx.catalog_item_opt(&id)?.map(|item| item.catalog_type))
}

/// The currency code of object `id` of the reference dimension `dim`, taken from the `currency`
/// catalog item that the object's first currency reference field names (for a contract or a bank
/// account). `None` if there is no such item (hryvnia) or the object no longer exists.
fn currency_code_of(
    ctx: &dyn crate::InteractiveReads,
    dim: &DimDef,
    id: &str,
) -> Result<Option<String>> {
    let Some(meta) = dim
        .ref_type
        .as_deref()
        .and_then(|t| ctx.app().catalog_meta(t))
    else {
        return Ok(None);
    };
    let Some(field) = meta
        .fields
        .iter()
        .find(|f| f.ref_type.as_deref() == Some("currency"))
    else {
        return Ok(None);
    };
    let Ok(id) = kernel::Id::parse(id) else {
        return Ok(None);
    };
    let Some(item) = ctx.catalog_item_opt(&id)? else {
        return Ok(None);
    };
    let Some(currency) = item.data.get(&field.name).and_then(Value::as_str) else {
        return Ok(None);
    };
    let Ok(currency) = kernel::Id::parse(currency) else {
        return Ok(None);
    };
    Ok(ctx
        .catalog_item_opt(&currency)?
        .map(|c| c.code)
        .filter(|c| !c.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(amount: i64, qty: Option<i64>, cur: Option<(i64, &str)>) -> DocGlRow {
        DocGlRow {
            line_no: 1,
            part: String::new(),
            source_label: String::new(),
            date: NaiveDate::from_ymd_opt(2026, 3, 3).unwrap_or_default(),
            dr: "281".into(),
            dr_repr: String::new(),
            dr_sub: vec![],
            dr_sub_repr: vec![],
            cr: "631".into(),
            cr_repr: String::new(),
            cr_sub: vec![],
            cr_sub_repr: vec![],
            amount: Amount::from_int(amount),
            content: String::new(),
            qty: qty.map(Qty::from_int),
            cr_qty: None,
            qty_unit: None,
            cr_qty_unit: None,
            cur_amount: cur.map(|(a, c)| {
                kernel::CurAmount::new(
                    Amount::from_int(a),
                    kernel::Currency::iso(c).unwrap_or(kernel::Currency::EUR),
                )
            }),
            currency: cur.map(|(_, c)| Some(c.to_string())),
            explains: None,
            origin: None,
            origin_repr: None,
            dr_analytics: SideAnalytics::default(),
            cr_analytics: SideAnalytics::default(),
            origin_analytics: SideAnalytics::default(),
        }
    }

    /// Adds up every entry's amount, the quantities where present, and currency amounts only within
    /// one currency.
    #[test]
    fn the_total_adds_what_adds_up() {
        let one = GlTotal::of(&[
            row(100, Some(5), None),
            row(4100, None, Some((100, "USD"))),
            row(300, None, None),
        ]);
        assert_eq!(one.amount, Amount::from_int(4500));
        assert_eq!(one.qty, Some(Qty::from_int(5)));
        assert_eq!(
            one.cur_amount,
            Some(kernel::CurAmount::new(
                Amount::from_int(100),
                kernel::Currency::USD
            ))
        );
        assert_eq!(one.currency.as_deref(), Some("USD"));
        // 100 USD and 50 EUR do not add up: no currency amount
        let two = GlTotal::of(&[
            row(4100, None, Some((100, "USD"))),
            row(2250, None, Some((50, "EUR"))),
        ]);
        assert_eq!(two.amount, Amount::from_int(6350));
        assert_eq!((two.qty, two.cur_amount, two.currency), (None, None, None));
        // A currency amount with an unknown currency is not added to the dollars.
        let mut unknown = row(2250, None, Some((50, "EUR")));
        unknown.currency = None;
        let three = GlTotal::of(&[row(4100, None, Some((100, "USD"))), unknown]);
        assert_eq!((three.cur_amount, three.currency), (None, None));
    }
}
