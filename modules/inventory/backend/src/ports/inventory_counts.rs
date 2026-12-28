//! The warehouses of the counts before the annual statements
//! (`module_sdk_ledger::ports::InventoryCounts`; Положення про інвентаризацію № 879, розд. I п. 10):
//! those with a stock on the books, and the counts of them.

use std::collections::BTreeSet;

use module_sdk_ledger::ports::{CountObject, CountRecord, InventoryCounts};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::{Kind, Ref, TypedRow};

use crate::documents::inventory_count::{
    CountTotals, InventoryCount, InventoryCountHeader, InventoryCountTables,
};

/// [`InventoryCounts`] of the warehouses.
pub struct WarehouseCounts;

impl InventoryCounts for WarehouseCounts {
    fn objects(&self, ctx: &dyn PostingReads, org: &Id, at: Date) -> Result<Vec<CountObject>> {
        let s = StockRecord::F;
        let rows = ctx.balance(
            StockRecord::CODE,
            org,
            MomentBound::end_of_day(at),
            &DimFilter::new(),
            &[s.warehouse.name(), s.item.name()],
        )?;
        let mut out = BTreeSet::new();
        for row in &rows {
            if row.qty(s.qty.name())?.is_zero() {
                continue;
            }
            if let Some(warehouse) = row.ref_id(s.warehouse)? {
                out.insert(CountObject::warehouse(Ref::new(warehouse)));
            }
        }
        Ok(out.into_iter().collect())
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
            types: Some(vec![InventoryCount::CODE.to_string()]),
            from: Some(from),
            to: Some(to),
            include_deleted: Some(false),
            ..Default::default()
        })?;
        let t = CountTotals::F;
        let mut out = Vec::with_capacity(docs.len());
        for doc in docs {
            let counted = !doc.rows(InventoryCountTables::F.goods.name()).is_empty();
            let warehouse = doc.header.read(InventoryCountHeader::F.warehouse)?;
            out.push(CountRecord {
                document: doc.id,
                date: doc.date,
                covers: warehouse
                    .filter(|_| counted)
                    .map(CountObject::warehouse)
                    .into_iter()
                    .collect(),
                shortage: doc.totals.read(t.shortage_amount)?,
                surplus: doc.totals.read(t.surplus_amount)?,
                findings: None,
            });
        }
        Ok(out)
    }
}
