//! Extensions of objects the module does not own: one file per target, with its fields and behavior
//! together.
//!
//! * [`purchase`]: a purchase received straight into a store at sale prices, with the store
//!   registers it moves and records through the port `module_sdk_ledger::stock::RetailPricing`
//!   (`crate::ports`);
//! * [`warehouse`]: the contract «Роздрібна торгівля» with the first retail warehouse.

pub mod purchase;
pub mod warehouse;

use module_sdk_ledger::ModuleBuilder;

/// Registers the extensions.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.extend::<purchase::StoreOfPurchase>()
        .extend::<warehouse::ContractOfFirstShop>();
}
