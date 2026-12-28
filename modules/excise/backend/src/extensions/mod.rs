//! What the module adds to the cards of the core for the report № 1-ОП, one file per card.
//!
//! * [`item`]: the kind of product and what one unit holds (litres, pieces, net mass);
//! * [`organization`]: its licences of wholesale trade;
//! * [`counterparty`]: the licence of a buyer;
//! * [`warehouse`]: the number of the storage place in the register.

pub mod counterparty;
pub mod item;
pub mod organization;
pub mod warehouse;

use module_sdk_ledger::ModuleBuilder;

/// Registers the extensions.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.extend::<item::ExciseOfItem>();
    m.extend::<organization::LicencesOfOrganization>();
    m.extend::<counterparty::LicenceOfBuyer>();
    m.extend::<warehouse::StoragePlace>();
}
