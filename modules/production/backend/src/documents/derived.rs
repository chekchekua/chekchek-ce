//! The derived fields of production documents (`module_sdk_ledger::meta::derived`): values that the
//! program takes from another field, object or policy until the accountant changes them by hand.
//! These are the division of a new document from the policy, the typical settings of a division,
//! the materials warehouse of a division, the conditional supply mark from the VAT status of the
//! organization and the account of a shortage of work in progress. The rules are declared on the
//! fields (`derived(rule, &[from])`) and registered here; the recalculation of a type never writes
//! these fields.

use std::sync::Arc;

use module_sdk_ledger::ReadCtx;
use module_sdk_ledger::analytics::resolve::kept_on;
use module_sdk_ledger::meta::ADDRESS_ACCOUNT;
use module_sdk_ledger::meta::derived::{
    DeriveScope, Derived, blank, offers, or_gone, or_undecided,
};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Kind, Ref, TypedRow as _};
use serde_json::{Value, json};

use super::defect_act::{DefectKind, DefectSource};
use super::material_issue::{IssueAccount, MaterialIssueHeader};
use super::production_order::ProductionOrderHeader;
use super::production_output::ProductionOutputHeader;
use super::wip_count::{ShortageAccount, WipLine};
use crate::model::ORDER_TYPE;
use crate::model::divisions::{
    self, CapacityMeasure, DirectBase, OutputKind, OverheadBase, WipMethod,
};
use crate::queries::cost_objects;

/// The division of a production document: that of the production order it executes (`order`),
/// otherwise the division of the production policy on the date, otherwise the organization's only
/// main division (`common::default_division`).
pub const DIVISION: &str = "production.division";
/// The settings of «Налаштування виробничого підрозділу» typical for its division: the closing
/// level by the kind of the division (auxiliary: 1, main: 2), no WIP valuation, direct costs by
/// direct materials, overhead by direct wages, capacity in output, products (production.md §4.1).
pub const DIVISION_SETUP: &str = "production.divisionSetup";
/// The materials warehouse of an output: the warehouse (комора) of its division.
pub const MATERIALS_WAREHOUSE: &str = "production.materialsWarehouse";
/// The kind and the place of a defect of a new act: a final defect found in production.
pub const DEFECT: &str = "production.defect";
/// The conditional supply mark of a defect act (пп. «г» п. 198.5 ПКУ).
pub const DEFECT_CONDITIONAL_SUPPLY: &str = "production.defectConditionalSupply";
/// The account for a shortage of work in progress: 91 (НП(С)БО 16 п. 15.9).
pub const SHORTAGE_ACCOUNT: &str = "production.shortageAccount";

/// The conditional supply mark of a work-in-progress count: set for a VAT payer with a shortage,
/// because the materials in it are used outside the business activity (пп. «г» п. 198.5 ПКУ).
/// Without a shortage there is no mark.
pub const WIP_CONDITIONAL_SUPPLY: &str = "production.wipConditionalSupply";
/// The price of possible use and the product of a returnable waste row of an output, taken from the
/// specification of the one main product of the document that gives the row's item (НП(С)БО 16
/// п. 12, production.md §5.2).
pub const WASTE_BY_SPEC: &str = "production.wasteBySpec";
/// The cost object of the production order that the document executes, where the organization keeps
/// orders on the account of the costs: the direct costs of an order go to its object (НП(С)БО 16
/// п. 11, 12).
pub const ORDER_OBJECT: &str = "production.orderObject";
/// The cost object of a work or a service handed over: that of the document, otherwise the only one
/// that has costs of it on 23.
pub const DELIVERED_OBJECT: &str = "production.deliveredObject";

/// The document of a scope's form (its header and tables), for the rules that read the whole form.
fn scope_doc(s: &DeriveScope<'_>) -> Option<Document> {
    let (Some(org), Some(date), Some(tables)) = (s.org, s.date, s.tables) else {
        return None;
    };
    let mut doc = Document::new(s.form, org, date);
    doc.header = s.header.clone();
    doc.tables = tables.clone();
    Some(doc)
}

/// A reference's id as a field value.
fn id_value<K: Kind>(r: Ref<K>) -> Value {
    Value::String(r.id().to_string())
}

/// Registers the derived field rules of the module's documents.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.derive_rule(DIVISION, offers(division));
    m.derive_rule(DIVISION_SETUP, or_gone(division_setup));
    m.derive_rule(MATERIALS_WAREHOUSE, or_undecided(materials_warehouse));
    m.derive_rule(DEFECT, or_gone(defect));
    m.derive_rule(
        DEFECT_CONDITIONAL_SUPPLY,
        or_gone(defect_conditional_supply),
    );
    m.derive_rule(SHORTAGE_ACCOUNT, or_gone(shortage_account));
    m.derive_rule(WIP_CONDITIONAL_SUPPLY, or_gone(wip_conditional_supply));
    m.derive_rule(WASTE_BY_SPEC, Arc::new(waste_by_spec));
    m.derive_rule(ORDER_OBJECT, or_gone(order_object));
    m.derive_rule(DELIVERED_OBJECT, or_gone(delivered_object));
}

/// The division of a document: of the production order it executes, or the default one.
fn division(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<Value>> {
    // The division of the production order the document executes (material issue, output).
    if let Some(order) = s.id("order") {
        return Ok(ctx
            .document_opt(&order)?
            .and_then(|o| o.header.get("division").cloned())
            .filter(|v| !blank(v)));
    }
    let (Some(org), Some(date)) = (s.org, s.date) else {
        return Ok(None);
    };
    Ok(super::common::default_division(ctx, &org, date)?.map(id_value))
}

/// The settings of a division until the accountant changes them.
fn division_setup(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<Value>> {
    Ok(match s.field {
        "closingLevel" => {
            let Some(d) = s.id("division") else {
                return Ok(None);
            };
            match ctx.catalog_item_opt(&d)? {
                Some(div) => Some(json!(i64::from(divisions::kind_of(&div)?.default_level()))),
                None => None,
            }
        }
        "wipMethod" => Some(json!(WipMethod::None.code())),
        "directBase" => Some(json!(DirectBase::DirectMaterials.code())),
        "overheadBase" => Some(json!(OverheadBase::DirectWages.code())),
        "capacityMeasure" => Some(json!(CapacityMeasure::OutputQty.code())),
        "outputKind" => Some(json!(OutputKind::Products.code())),
        _ => None,
    })
}

/// The warehouse of the materials of a division, by its settings.
fn materials_warehouse(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<Value>> {
    let (Some(org), Some(date)) = (s.org, s.date) else {
        return Ok(None);
    };
    let Some(division) = s.id("division") else {
        return Ok(None);
    };
    let settings = divisions::settings(ctx, &org, Some(Ref::new(division)), date)?;
    Ok(settings.warehouse.map(|w| Value::String(w.to_string())))
}

/// The kind and the source of a new defect act.
fn defect(_: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<Value>> {
    Ok(match s.field {
        "defectKind" => Some(json!(DefectKind::Final.code())),
        "source" => Some(json!(DefectSource::Production.code())),
        _ => None,
    })
}

/// The mark of the conditional supply (п. 198.5 ПКУ) of a defect act.
fn defect_conditional_supply(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<Value>> {
    let (Some(org), Some(date)) = (s.org, s.date) else {
        return Ok(None);
    };
    let code = |f: &str| s.get(f).and_then(Value::as_str).map(str::to_string);
    let source = code("source");
    // An external defect is always above the norms (НП(С)БО 16 п. 14): the materials of the
    // product are used outside the business activity (пп. «г» п. 198.5 ПКУ).
    if source.as_deref() == Some(DefectSource::Customer.code()) {
        return Ok(Some(Value::Bool(payer(ctx, &org, date)?)));
    }
    // A defect found in the shop or in the warehouse of finished goods: the materials in it are
    // the same.
    let final_defect = code("defectKind")
        .as_deref()
        .is_none_or(|c| c == DefectKind::Final.code());
    if !final_defect {
        return Ok(None);
    }
    // saturate(input): «У межах норм» of the form being typed: the save check names a value
    // that is not a flag; a blank one takes the default, within the norms (the field's
    // `default_value`, which the type's recalculation writes)
    let within = s.get("withinNorm").and_then(Value::as_bool).unwrap_or(true);
    Ok(Some(if within {
        // Within the norms there is no conditional supply.
        Value::Null
    } else {
        Value::Bool(payer(ctx, &org, date)?)
    }))
}

/// The account of a shortage that a count of WIP found.
fn shortage_account(_: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<Value>> {
    let Some(row) = s.row else {
        return Ok(None);
    };
    // saturate(input): the value comes from a form being typed or saved; the generic check
    // on save reports a malformed field
    let line = WipLine::read_draft(row).value;
    // A shortage: fewer in fact than by the records (`wip_count::differences`).
    let shortage = line
        .book_qty
        .zip(line.qty)
        .is_some_and(|(book, actual)| actual < book);
    Ok(shortage.then(|| json!(ShortageAccount::Overhead.code())))
}

/// The mark of the conditional supply (п. 198.5 ПКУ) of a count of WIP.
fn wip_conditional_supply(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<Value>> {
    let Some(doc) = scope_doc(s) else {
        return Ok(None);
    };
    if !super::wip_count::differences::has_shortage(&doc)? {
        return Ok(Some(Value::Null));
    }
    Ok(Some(Value::Bool(payer(ctx, &doc.org, doc.date)?)))
}

/// The price and the product of a waste row by the specification of the product.
fn waste_by_spec(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Derived> {
    let (Some(doc), Some(item)) = (scope_doc(s), s.id("item")) else {
        return Ok(Derived::Gone);
    };
    let (waste, _) = super::production_output::fill::spec_waste(ctx, &doc)?;
    let product = s.id("product");
    let found: Vec<_> = waste
        .iter()
        .filter(|x| x.item.id() == item)
        .filter(|x| s.field == "product" || product.is_none_or(|p| p == x.product.id()))
        .collect();
    let [x] = found.as_slice() else {
        // A specification changed since the output keeps what the row took from it; a
        // product that left the document does not.
        let made = match product {
            Some(p) => super::production_output::fill::makes(&doc, p)?,
            None => false,
        };
        return Ok(if made {
            Derived::Undecided
        } else {
            Derived::Gone
        });
    };
    Ok(match s.field {
        "price" => Derived::Offer(serde_json::to_value(x.price)?),
        "product" => Derived::Value(id_value(x.product)),
        _ => Derived::Gone,
    })
}

/// The cost object of the order of the document, on 23 or on the account of its cost address (a
/// requisition may repair a defect on 24). The overhead (91) has no object: the closing allocates
/// it (НП(С)БО 16 п. 16).
fn order_object(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<Value>> {
    let (Some(org), Some(date), Some(order)) = (s.org, s.date, s.id("order")) else {
        return Ok(None);
    };
    let address = s.value(MaterialIssueHeader::F.expense);
    let account = match address.and_then(|a| a.get(ADDRESS_ACCOUNT)) {
        Some(typed) => typed.as_str().and_then(IssueAccount::parse),
        None => Some(IssueAccount::Production),
    };
    let Some(account @ (IssueAccount::Production | IssueAccount::Defects)) = account else {
        return Ok(None);
    };

    let object = match ctx.document_opt(&order)? {
        Some(order) => order.header.read(ProductionOrderHeader::F.cost_object)?,
        None => None,
    };
    let Some(object) = object else {
        return Ok(None);
    };
    let kept = kept_on(ctx, &org, date, &account.account(), ORDER_TYPE)?;
    Ok(kept.then(|| id_value(object)))
}

/// The cost object of a row of works: that of the document, or the one object with costs of the
/// service on 23 at the date.
/// Several objects are the accountant's choice.
fn delivered_object(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<Value>> {
    let (Some(org), Some(date), Some(service)) = (s.org, s.date, s.id("item")) else {
        return Ok(None);
    };
    if let Some(object) = s.id(ProductionOutputHeader::F.job_object.name()) {
        return Ok(Some(Value::String(object.to_string())));
    }

    let service = Ref::new(service);
    let objects = cost_objects::with_costs(ctx, &org, service, date)?;
    Ok(match objects.as_slice() {
        [(object, _)] => Some(Value::String(object.to_string())),
        _ => None,
    })
}

/// Whether the organization is a VAT payer on the date (the tax profile of the core).
fn payer(ctx: &ReadCtx<'_>, org: &Id, date: Date) -> Result<bool> {
    let reads: &dyn module_sdk_ledger::BoundedReads = ctx;
    reads.is_vat_payer(org, date)
}
