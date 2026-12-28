//! The module's methods, one file per method.

mod turnover_report_fill;

pub use turnover_report_fill::TurnoverReportFill;

use module_sdk_ledger::ModuleBuilder;

/// Registers the methods.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.usecase(TurnoverReportFill);
}
