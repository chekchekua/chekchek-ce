//! The ports the module provides: the usage of an asset (`module_sdk_ledger::ports::AssetUsage`),
//! so that the objects other modules link to the card of an asset (the objects of local taxes) know
//! whether it is in use without depending on this crate; the tax figures of the assets
//! (`module_sdk_ledger::ports::AssetTaxes`) for the profit tax and the deferred tax of the closing
//! module; the disposal of an asset in use by a document of another module
//! (`module_sdk_ledger::ports::AssetDisposals`: the return of a finance lease object); and the
//! compensating VAT liabilities in the initial cost (`module_sdk_ledger::ports::AssetTaxCost`). It
//! also contributes the assets to count before the annual statements
//! (`module_sdk_ledger::ports::InventoryCounts`).

mod asset_disposals;
mod asset_tax_cost;
mod asset_taxes;
mod asset_usage;
mod inventory_counts;

use module_sdk_ledger::ModuleBuilder;

use crate::queries::card_reconciliation;

pub use asset_disposals::DisposalsPort;
pub use asset_tax_cost::TaxCostPort;
pub use asset_taxes::TaxesPort;
pub use asset_usage::UsagePort;
pub use inventory_counts::AssetCounts;

/// Provides the module's ports.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn module_sdk_ledger::ports::AssetUsage>(UsagePort);
    m.contribute::<dyn module_sdk_ledger::ports::AssetTaxes>(TaxesPort);
    m.contribute::<dyn module_sdk_ledger::ports::AssetDisposals>(DisposalsPort);
    m.contribute::<dyn module_sdk_ledger::ports::AssetTaxCost>(TaxCostPort);
    m.contribute::<dyn module_sdk_ledger::ports::InventoryCounts>(AssetCounts);
    m.contribute::<module_sdk_ledger::invariants::CardReconciliations>(
        module_sdk_ledger::invariants::CardReconciliation {
            rows: card_reconciliation::rows,
        },
    );
}
