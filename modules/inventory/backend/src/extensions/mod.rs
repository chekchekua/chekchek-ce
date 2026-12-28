//! What the module adds to objects it does not own, one file per target.
//!
//! * [`item`]: the regrading offset group on the card of a core item (Положення № 879, розд. IV
//!   п. 5);
//! * [`item_set`]: the composition of a goods set on the card of a core item (НП(С)БО 9 п. 16).

pub mod item;
pub mod item_set;

use module_sdk_ledger::ModuleBuilder;

/// Registers the extensions.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.extend::<item::RegradingOfItem>();
    m.extend::<item_set::SetOfItem>();
}
