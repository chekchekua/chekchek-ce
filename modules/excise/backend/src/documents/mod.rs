//! The module's document: «Звіт № 1-ОП» ([`turnover_report`]).

pub mod turnover_report;

pub use turnover_report::TurnoverReport;

use module_sdk_ledger::ModuleBuilder;

/// Registers the document type with its print form.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    turnover_report::register(m);
}
