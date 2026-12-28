//! The closing step of the module: [`consignment.checks`].

mod committent_checks;
pub mod consignment_checks;

use module_sdk_ledger::ModuleBuilder;

/// Registers the closing step.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.closing_step(consignment_checks::ConsignmentChecks);
}
