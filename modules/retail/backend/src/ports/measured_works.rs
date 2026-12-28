//! The provider of the port `module_sdk_ledger::ports::MeasuredWorks`: the revenue of a shop by its
//! Z-reports, with VAT and without VAT and the retail excise, the returns taken off. The payroll
//! pays the sellers a percent of it without depending on this crate.

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kernel::trace::DocRef;
use module_sdk_ledger::kinds::{Organization, Warehouse};
use module_sdk_ledger::ports::{MeasuredWork, MeasuredWorks, WorkMeasure, WorkOf};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref, TypedRow};

use crate::documents::retail_sales_report::{RetailSalesReport, ZReportHeader, ZReportTables};
use crate::model::catalogs::{RetailStore, RetailStoreData};

/// [`MeasuredWorks`] over the posted Z-reports.
pub struct ShopRevenue;

impl MeasuredWorks for ShopRevenue {
    fn works(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: Ref<Organization>,
        from: Date,
        to: Date,
    ) -> Result<Vec<MeasuredWork>> {
        let mut warehouses: BTreeMap<Id, Option<Ref<Warehouse>>> = BTreeMap::new();
        let mut out = Vec::new();
        for doc in ctx.documents_of_period(&org.id(), RetailSalesReport::CODE, from, to)? {
            let store = doc.header.read_req(ZReportHeader::F.store.store)?.id();
            let known = match warehouses.get(&store) {
                Some(known) => *known,
                None => {
                    let known = warehouse_of(ctx, &store)?;
                    warehouses.insert(store, known);
                    known
                }
            };
            let Some(warehouse) = known else {
                continue;
            };

            let (gross, net) = revenue(&doc)?;
            for (measure, sum) in [
                (WorkMeasure::Revenue, gross),
                (WorkMeasure::RevenueNet, net),
            ] {
                out.push(MeasuredWork {
                    document: DocRef::new(doc.id, &doc.doc_type, &doc.number, doc.date),
                    of: WorkOf::Shop(warehouse),
                    measure,
                    quantity: Exact::new(sum.decimal()),
                    is_assumed: false,
                });
            }
        }
        Ok(out)
    }
}

/// The warehouse of a shop by its card, also of one marked for deletion: its reports stay.
fn warehouse_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    store: &Id,
) -> Result<Option<Ref<Warehouse>>> {
    let card = ctx.catalog_item_of(RetailStore::CODE, store)?;
    Ok(card.data_draft::<RetailStoreData>().strict()?.warehouse)
}

/// The revenue of a Z-report less its returns: with VAT, and without VAT and the retail excise.
fn revenue(doc: &Document) -> Result<(Amount, Amount)> {
    let t = ZReportTables::F;
    let (mut gross, mut taxes) = (Amount::ZERO, Amount::ZERO);
    let taxes_of = |vat: Amount, excise: Option<Amount>| match excise {
        Some(excise) => vat + excise,
        None => vat,
    };
    for row in doc.table(t.sales)? {
        gross += row.base.amount.amount();
        taxes += taxes_of(row.vat, row.excise);
    }
    for row in doc.table(t.returns)? {
        gross -= row.base.amount.amount();
        taxes -= taxes_of(row.vat, row.excise);
    }
    Ok((gross, gross - taxes))
}
