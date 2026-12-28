//! The module's own registers, one file each. The stock itself is the core register `stock`.
//!
//! * [`low_value_in_use`]: the low-value items in use, by responsible person and place, quantity
//!   only (НП(С)БО 9 п. 23).

pub mod low_value_in_use;

pub use low_value_in_use::LowValueRecord;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::typed::RegisterRecord;

/// Registers the registers.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.register(LowValueRecord::register_def());
}
