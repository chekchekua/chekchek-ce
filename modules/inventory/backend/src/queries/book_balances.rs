//! A warehouse's book balance by item (the `stock` register) and the unit cost of a balance. The
//! inventory count compares the counted quantities with them, and the write-down to net realisable
//! value starts from them (Положення про інвентаризацію активів та зобов'язань, наказ Мінфіну від
//! 02.09.2014 № 879; П(С)БО 9 п. 24).

use std::collections::HashMap;

use module_sdk_ledger::kinds::{Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::RegKey;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::Ref;

use crate::documents::common::stock_moment;
use crate::domain::costing::StockKey;
use crate::queries::costing_state::state_before;

/// Returns a warehouse's book balance by item just before `at`.
///
/// The warehouse is the first dimension of `stock`, so this is a bounded read of one register key;
/// the forms of the count and of the write-down read it.
pub fn book_balances(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    warehouse: Ref<Warehouse>,
    at: Moment,
) -> Result<HashMap<Ref<Item>, (Qty, Amount)>> {
    let f = StockRecord::F;
    let rows = ctx.key_balance(
        StockRecord::CODE,
        org,
        MomentBound::Before(at),
        &RegKey::of(warehouse.id()),
        &[f.item.name()],
    )?;
    let mut out = Vec::new();
    for r in rows {
        if let Some(i) = r.ref_id(f.item)? {
            out.push((
                Ref::new(i),
                (r.qty(f.qty.name())?, r.amount(f.amount.name())?),
            ));
        }
    }
    Ok(out.into_iter().collect())
}

/// The books of a warehouse as a document looks at them: at the document's moment.
#[derive(Debug, Clone, Copy)]
pub struct WarehouseBooks {
    org: Id,
    warehouse: Ref<Warehouse>,
    at: Moment,
}

impl WarehouseBooks {
    /// The books of `warehouse` at the moment of `doc` ([`stock_moment`]).
    pub fn of(doc: &Document, warehouse: Ref<Warehouse>) -> Self {
        WarehouseBooks {
            org: doc.org,
            warehouse,
            at: stock_moment(doc),
        }
    }

    /// [`book_balances`] of the warehouse.
    pub fn balances(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
    ) -> Result<HashMap<Ref<Item>, (Qty, Amount)>> {
        book_balances(ctx, &self.org, self.warehouse, self.at)
    }

    /// The unit cost of an item in the books (Положення № 879, розд. II п. 20 абз. 2: «відповідно
    /// до їх оцінки в регістрах бухгалтерського обліку»): of its balance `(quantity, amount)`, or
    /// without a positive balance the last unit cost the item had in the warehouse (the reference
    /// cost of the costing). It is zero for an item that never had one: the value of such a surplus
    /// is an estimate of the accountant (МР № 2 п. 2.14), and the default price of the card is a
    /// sale price, above the net realisable value (НП(С)БО 9 п. 4, 24).
    pub fn unit_cost(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        item: Ref<Item>,
        (qty, amount): (Qty, Amount),
    ) -> Result<Price> {
        if qty.is_positive()
            && let Some(p) = amount.unit_price(qty)
        {
            return Ok(p);
        }
        self.last_unit_cost(ctx, item)
    }

    /// The last unit cost the item had in the warehouse, for one without a positive balance
    /// ([`Self::unit_cost`]).
    pub fn last_unit_cost(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        item: Ref<Item>,
    ) -> Result<Price> {
        let key = StockKey::new(self.warehouse, item);
        let state = state_before(ctx, &self.org, &key, self.at, None)?;
        Ok(state
            .reference
            .and_then(|r| r.amount.unit_price(r.qty))
            // saturate: the item never had a cost in the warehouse: no value to suggest
            .unwrap_or(Price::ZERO))
    }
}
