//! A new warehouse of the kind «Роздрібний» is the first step to a shop: an organization that turned
//! retail on after its creation gets the contract «Роздрібна торгівля» here, as the wizard «Нове
//! підприємство» gives it to a new one ([`ensure_contract`]).
//!
//! The contract must be there before the first retail document, not after it: the tax invoices of
//! the day and the adjustments of returns are grouped by the contract, so a shop whose first Z-report
//! has none and the next one has it would get two invoices for a day. For the same reason an
//! organization that already has a shop keeps its books as they are.

use module_sdk_ledger::core_catalogs::{OrganizationData, WarehouseData, WarehouseKind};
use module_sdk_ledger::document::Event;
use module_sdk_ledger::extension::{Draft, Extension, Of, Read};
use module_sdk_ledger::kinds::{Organization, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, NoFields, NoTables, TypedRow};

use crate::model::catalogs::Store;
use crate::model::nonpayer::ensure_contract;

/// The contract «Роздрібна торгівля» of an organization that gets its first retail warehouse.
pub struct ContractOfFirstShop;

impl Extension for ContractOfFirstShop {
    type On = Of<Warehouse>;
    type Fields = NoFields;
    type Tables = NoTables;

    fn after(tx: &mut WriteCtx<'_>, on: &Read<Self>, _ext: &Draft<Self>, e: Event) -> Result<()> {
        match e {
            Event::Created => {}
            Event::Posted | Event::Unposted | Event::Deleted => return Ok(()),
        }
        if on.item.is_group
            || on.item.data.read(WarehouseData::F.kind)? != Some(WarehouseKind::Retail)
        {
            return Ok(());
        }

        for org in without_shops(tx)? {
            ensure_contract(tx, &org)?;
        }
        Ok(())
    }
}

/// The organizations with retail that have no shop yet.
fn without_shops(tx: &WriteCtx<'_>) -> Result<Vec<Id>> {
    let read = tx.read();
    let mut out = Vec::new();
    for org in read.catalog_items(Organization::CODE, None)? {
        let card = org.data_draft::<OrganizationData>().strict()?;
        if card.has_retail == Some(true) && Store::of_org(&read, &org.id)?.is_empty() {
            out.push(org.id);
        }
    }
    Ok(out)
}
