//! The module's closing step, «Контроль банку і каси» (`cash.control`, order 5): diagnostics only,
//! in a folder split by responsibility.

pub mod cash_control;

pub use cash_control::{CashControl, MONEY_DOC_TYPES};

use module_sdk_ledger::ModuleBuilder;

/// Registers the closing step.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.closing_step(CashControl);
}
