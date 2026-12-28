//! The ports the module provides: the costing protocol of the core's stock service
//! (`module_sdk_ledger::stock::CostingProvider`), so that production, retail and other modules can
//! preview the cost of their issues without depending on this crate; and the norms of natural loss
//! from its catalog (`module_sdk_ledger::ports::NaturalLossNorms`), which the shop write-off reads;
//! and the goods sets by the composition on the item card
//! (`module_sdk_ledger::ports::ItemSets`), which a sale writes off by their parts; what a document
//! of the warehouse did with the goods (`module_sdk_ledger::ports::GoodsFlows`); and the warehouses
//! to count before the annual statements (`module_sdk_ledger::ports::InventoryCounts`).

mod costing;
mod goods_flows;
mod inventory_counts;
mod natural_loss;

use crate::extensions::item_set::InventorySets;
use module_sdk_ledger::prelude::*;

pub use costing::InventoryCosting;
pub use inventory_counts::WarehouseCounts;
pub use natural_loss::InventoryLossNorms;

/// Provides the module's ports.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn module_sdk_ledger::stock::CostingProvider>(InventoryCosting);
    m.contribute::<dyn module_sdk_ledger::ports::NaturalLossNorms>(InventoryLossNorms);
    m.contribute::<dyn module_sdk_ledger::ports::ItemSets>(InventorySets);
    m.contribute::<dyn module_sdk_ledger::ports::GoodsFlows>(goods_flows::WarehouseFlows);
    m.contribute::<dyn module_sdk_ledger::ports::InventoryCounts>(WarehouseCounts);
}
