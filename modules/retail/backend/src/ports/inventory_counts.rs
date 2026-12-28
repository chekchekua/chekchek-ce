//! The shops at sale prices of the counts before the annual statements
//! (`module_sdk_ledger::ports::InventoryCounts`; Положення про інвентаризацію № 879, розд. I п. 10):
//! those with goods on the books, and the counts of them.

use module_sdk_ledger::ports::{CountObject, CountRecord, InventoryCounts};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{RegisterRecord, TypedRow};

use crate::documents::fields::StoreField;
use crate::documents::retail_inventory::{InventoryTables, InventoryTotals, RETAIL_INVENTORY};
use crate::model::catalogs::retail_store::Store;
use crate::registers::RetailStockRecord;

/// [`InventoryCounts`] of the shops.
pub struct ShopCounts;

impl InventoryCounts for ShopCounts {
    fn objects(&self, ctx: &dyn PostingReads, org: &Id, at: Date) -> Result<Vec<CountObject>> {
        let f = RetailStockRecord::F;
        let rows = ctx.balance(
            RetailStockRecord::CODE,
            org,
            MomentBound::end_of_day(at),
            &DimFilter::new(),
            &[f.warehouse.name()],
        )?;
        let mut out = Vec::new();
        for row in &rows {
            let stock = RetailStockRecord::from_reg_row(row)?;
            if stock.qty.is_zero() && stock.sale.is_zero() {
                continue;
            }
            out.extend(stock.warehouse.map(CountObject::warehouse));
        }
        Ok(out)
    }

    fn counts(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        from: Date,
        to: Date,
    ) -> Result<Vec<CountRecord>> {
        let docs = ctx.all_documents(&DocFilter {
            org: Some(*org),
            types: Some(vec![RETAIL_INVENTORY.to_string()]),
            from: Some(from),
            to: Some(to),
            include_deleted: Some(false),
            ..Default::default()
        })?;
        let t = InventoryTotals::F;
        let mut out = Vec::with_capacity(docs.len());
        for doc in docs {
            let counted = !doc.rows(InventoryTables::F.goods.name()).is_empty();
            let shop = match doc.header.read(StoreField::F.store)?.filter(|_| counted) {
                Some(store) => {
                    let field = StoreField::F.store.name();
                    Some(Store::load(ctx, org, &store, field)?.warehouse)
                }
                None => None,
            };
            out.push(CountRecord {
                document: doc.id,
                date: doc.date,
                covers: shop.map(CountObject::warehouse).into_iter().collect(),
                shortage: doc.totals.read(t.shortage)?,
                surplus: doc.totals.read(t.surplus)?,
                findings: None,
            });
        }
        Ok(out)
    }
}
