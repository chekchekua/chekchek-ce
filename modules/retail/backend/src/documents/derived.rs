//! The derived fields of retail documents and of the card of a store (`module_sdk_ledger::meta::derived`): values that the
//! program takes from another field or object until the accountant changes them by hand, namely the
//! PRRO fiscal number, the cash desk and the payment agent of a Z-report's store, a parcel's cash on
//! delivery, a refused parcel's warehouse, the VAT flag of a regrading offset, and the kind and the
//! VAT flag of a row of a write-off. The rules are declared on the fields
//! (`derived(rule, &[from])`) and registered here; a type's recalculation never writes these
//! fields.

use std::sync::Arc;

use module_sdk_ledger::ReadCtx;
use module_sdk_ledger::cash::CashDeskData;
use module_sdk_ledger::core_catalogs::WarehouseData;
use module_sdk_ledger::kinds::{CashDesk, Contract, Counterparty, Warehouse};
use module_sdk_ledger::meta::derived::{DeriveScope, offers, or_gone};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, FieldValue, Kind, Ref, TypedRow};
use serde_json::Value;

use super::retail_delivery_handover::HandoverHeader;
use super::retail_delivery_report::handover_total;
use super::retail_sales_report::ZReportHeader;
use super::retail_writeoff::loss_kind;
use crate::model::catalogs::retail_store::{STORE_ADDRESS, STORE_RESPONSIBLE};
use crate::model::catalogs::{RetailStoreData, Store};

/// A Z-report's PRRO fiscal number, taken from the card of its store.
pub const PRRO_FISCAL_NUMBER: &str = "retail.prroFiscalNumber";
/// The payment agent of «Інша форма оплати» of a Z-report, taken from the card of its store while the
/// report has such a payment; a stored report keeps the one it took.
pub const Z_REPORT_AGENT: &str = "retail.zReportAgent";
/// The contract with that agent, taken from the same card.
pub const Z_REPORT_AGENT_CONTRACT: &str = "retail.zReportAgentContract";
/// The cash desk of a Z-report: the desk whose card names the ПРРО of the report, else the desk of
/// the store; a stored report keeps the one it took.
pub const Z_REPORT_DESK: &str = "retail.zReportDesk";
/// The cash on delivery a delivery service collected for a parcel: the amount of the parcel (the
/// goods of its handover with VAT).
pub const COLLECTED: &str = "retail.collected";
/// The warehouse the refused goods return to: the warehouse they were sent from.
pub const RETURN_WAREHOUSE: &str = "retail.returnWarehouse";
/// The conditional supply flag for the sum difference of a regrading: on for a VAT payer (пп. «г»
/// п. 198.5 ПКУ; Положення № 879, розд. IV п. 5).
pub const PAYER_MARK: &str = "retail.payerMark";

/// The kind of a row of a write-off: by the reason in the header.
pub const LOSS_KIND: &str = "retail.lossKind";
/// The conditional supply flag of a row of a write-off: by its kind.
pub const LOSS_VAT_MARK: &str = "retail.lossVatMark";

/// The handover chosen in the field `handover` of the form.
fn handover(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<Document>> {
    match s.id("handover") {
        Some(id) => ctx.document_opt(&id),
        None => Ok(None),
    }
}

/// The agent and its contract on the card of the store of a Z-report with a payment by «Інша форма»;
/// `None` without such a payment or while the card does not name both.
fn agent_of_store(
    ctx: &ReadCtx<'_>,
    s: &DeriveScope<'_>,
) -> Result<Option<(Ref<Counterparty>, Ref<Contract>)>> {
    let f = ZReportHeader::F;
    let paid_otherwise = !s.header.read_or_default(f.sales_other)?.is_zero()
        || !s.header.read_or_default(f.returns_other)?.is_zero();
    let (Some(org), Some(store), true) = (s.org, s.id("store"), paid_otherwise) else {
        return Ok(None);
    };
    let store = Store::load(ctx, &org, &Ref::new(store), "store");
    Ok(module_sdk_ledger::unless_refused(store)?
        .and_then(|store| store.payment_agent.zip(store.payment_agent_contract)))
}

/// The cash desk of a Z-report by its ПРРО. The desk of the store comes first when its own card names
/// the number, and also when no card names it or several other cards do.
fn desk_of_prro(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<Ref<CashDesk>>> {
    let (Some(org), Some(store)) = (s.org, s.id("store")) else {
        return Ok(None);
    };
    let store = Store::load(ctx, &org, &Ref::new(store), "store");
    let Some(store) = module_sdk_ledger::unless_refused(store)? else {
        return Ok(None);
    };
    let number = s
        .header
        .read_or_default(ZReportHeader::F.prro_fiscal_number)?;
    let number = number.trim();
    if number.is_empty() {
        return Ok(store.cash_desk);
    }

    let mut named = Vec::new();
    for desk in ctx.catalog_items(CashDesk::CODE, Some(&org))? {
        let card = desk.data_draft::<CashDeskData>().strict()?;
        if card.prro.is_some_and(|prro| prro.trim() == number) {
            named.push(Ref::new(desk.id));
        }
    }
    Ok(match named.as_slice() {
        [only] => Some(*only),
        _ => store.cash_desk,
    })
}

/// The card of the warehouse chosen on the card of a store.
fn warehouse_of_store(
    ctx: &ReadCtx<'_>,
    s: &DeriveScope<'_>,
) -> Result<Option<<WarehouseData as FieldSet>::Draft>> {
    let Some(id) = s.id(RetailStoreData::F.warehouse.name()) else {
        return Ok(None);
    };
    match ctx.catalog_item_opt(&id)? {
        Some(card) if card.catalog_type == Warehouse::CODE => {
            Ok(Some(card.data_draft::<WarehouseData>().strict()?))
        }
        // The save rejects a reference to something else (the type of the field).
        Some(_) | None => Ok(None),
    }
}

/// Registers the rules of the card of a store: a new shop stands at the address of its warehouse,
/// and the person responsible for the warehouse answers for the shop.
fn register_store(m: &mut ModuleBuilder<'_>) {
    m.derive_rule(
        STORE_ADDRESS,
        offers(|ctx: &ReadCtx<'_>, s: &DeriveScope<'_>| {
            let address = warehouse_of_store(ctx, s)?.and_then(|card| card.address);
            Ok(address
                .filter(|address| !address.is_empty())
                .map(|address| Value::String(address.presentation())))
        }),
    );
    m.derive_rule(
        STORE_RESPONSIBLE,
        offers(|ctx: &ReadCtx<'_>, s: &DeriveScope<'_>| {
            let responsible = warehouse_of_store(ctx, s)?.and_then(|card| card.responsible);
            Ok(responsible.map(|person| person.write_value()))
        }),
    );
}

/// Registers the derived field rules of the module.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    register_store(m);
    m.derive_rule(
        super::retail_inventory::PREVIOUS_INVENTORY,
        or_gone(super::retail_inventory::derive_previous_inventory),
    );
    m.derive_rule(
        PRRO_FISCAL_NUMBER,
        // The number names the fiscal report: a stored Z-report keeps the one of its ПРРО when the
        // card of the store gets another.
        offers(|ctx: &ReadCtx<'_>, s: &DeriveScope<'_>| {
            let (Some(org), Some(store)) = (s.org, s.id("store")) else {
                return Ok(None);
            };
            // A store of another organization, or one marked for deletion, gives no number; the
            // save rejects the store itself (`Store::load`)
            let store = Store::load(ctx, &org, &Ref::new(store), "store");
            let Some(store) = module_sdk_ledger::unless_refused(store)? else {
                return Ok(None);
            };
            Ok(Some(Value::String(store.prro))
                .filter(|v| !module_sdk_ledger::meta::derived::blank(v)))
        }),
    );
    m.derive_rule(
        Z_REPORT_AGENT,
        // The agent that took the money of the day stays when the store changes its agent.
        offers(|ctx: &ReadCtx<'_>, s: &DeriveScope<'_>| {
            Ok(agent_of_store(ctx, s)?.map(|(agent, _)| agent.write_value()))
        }),
    );
    m.derive_rule(
        Z_REPORT_AGENT_CONTRACT,
        offers(|ctx: &ReadCtx<'_>, s: &DeriveScope<'_>| {
            Ok(agent_of_store(ctx, s)?.map(|(_, contract)| contract.write_value()))
        }),
    );
    m.derive_rule(
        Z_REPORT_DESK,
        offers(|ctx: &ReadCtx<'_>, s: &DeriveScope<'_>| {
            Ok(desk_of_prro(ctx, s)?.map(|desk| desk.write_value()))
        }),
    );
    m.derive_rule(
        COLLECTED,
        or_gone(|ctx: &ReadCtx<'_>, s: &DeriveScope<'_>| {
            let Some(h) = handover(ctx, s)? else {
                return Ok(None);
            };
            Ok(Some(module_sdk_ledger::typed::FieldValue::write_value(
                &handover_total(ctx, &h)?,
            )))
        }),
    );
    m.derive_rule(
        RETURN_WAREHOUSE,
        or_gone(|ctx: &ReadCtx<'_>, s: &DeriveScope<'_>| {
            let Some(h) = handover(ctx, s)? else {
                return Ok(None);
            };
            // The handover is a stored document: a damaged value is an error naming it.
            Ok(HandoverHeader::read_draft(&h.header)
                .strict()?
                .warehouse
                .map(|w| Value::String(w.id().to_string())))
        }),
    );
    m.derive_rule(LOSS_KIND, or_gone(loss_kind::of_reason));
    m.derive_rule(LOSS_VAT_MARK, or_gone(loss_kind::vat_mark));
    m.derive_force(LOSS_VAT_MARK, Arc::new(loss_kind::never_marked));
    m.derive_rule(
        PAYER_MARK,
        or_gone(|ctx: &ReadCtx<'_>, s: &DeriveScope<'_>| {
            let (Some(org), Some(date)) = (s.org, s.date) else {
                return Ok(None);
            };
            Ok(Some(Value::Bool(payer(ctx, &org, date)?)))
        }),
    );
}

/// Whether the organization is a VAT payer on the date (the tax profile of the core).
fn payer(ctx: &ReadCtx<'_>, org: &Id, date: Date) -> Result<bool> {
    let reads: &dyn module_sdk_ledger::BoundedReads = ctx;
    reads.is_vat_payer(org, date)
}
