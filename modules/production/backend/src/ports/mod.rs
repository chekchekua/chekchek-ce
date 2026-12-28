//! The ports the module provides: the distribution of the overhead of 91 by the module's closing
//! steps (`module_sdk_ledger::ports::OverheadDistributor`), through which the closing module's
//! fallback step
//! `closing.overhead_allocation` stands aside without naming this module; the materials in products
//! for Д4 of the VAT module (`module_sdk_ledger::ports::ProductMaterials`); and the work in
//! progress from its counts (`module_sdk_ledger::ports::WipCount`,
//! `module_sdk_ledger::ports::InventoryCounts`).

mod inventory_counts;
mod materials;
mod overhead;
mod wip;

use module_sdk_ledger::prelude::*;

pub use inventory_counts::WorkInProgressCounts;
pub use materials::PlannedMaterials;
pub use overhead::ProductionOverhead;
pub use wip::ProductionWipCounts;

/// Provides the module's ports.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn module_sdk_ledger::ports::OverheadDistributor>(ProductionOverhead);
    m.contribute::<dyn module_sdk_ledger::ports::ProductMaterials>(PlannedMaterials);
    m.contribute::<dyn module_sdk_ledger::ports::WipCount>(ProductionWipCounts);
    m.contribute::<dyn module_sdk_ledger::ports::InventoryCounts>(WorkInProgressCounts);
}
