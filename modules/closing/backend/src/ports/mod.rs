//! The core ports that the module provides and consumes («Порти»):
//!
//! * provides [`module_sdk_ledger::ports::ProfitTaxReturn`]: lines 01, 02 of the profit tax return,
//!   which the financial statements compare with form 2 ([`profit_tax_return`]);
//! * provides [`module_sdk_ledger::ports::UnassignedCosts`]: the option of the accounting policy for
//!   the costs of 23 without a cost object, which the steps of the cost accounting follow
//!   ([`unassigned_costs`]);
//! * contributes [`module_sdk_ledger::ports::InventoryCounts`]: the money, the settlements and the
//!   unfinished services to count, and their counts ([`inventory_counts`]);
//! * requires [`module_sdk_ledger::ports::IncomeStatementTotals`]: the income and the result before
//!   tax of the income statement, from which the profit tax starts
//!   ([`statements.income_statement`]; provided by mod-statements; the manifest declares the port
//!   required).

pub mod income_statement;
mod inventory_counts;
pub mod profit_tax_return;
mod unassigned_costs;

use module_sdk_ledger::ModuleBuilder;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    profit_tax_return::register(m);
    inventory_counts::register(m);
    unassigned_costs::register(m);
}
