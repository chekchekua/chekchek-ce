//! Ports of the core that the module provides and consumes (`module_sdk_ledger::ports`):
//!
//! * provides `BudgetPayee`, the payee of a local tax payment, which is the budget of its community
//!   ([`budget_payee`]; consumer: `mod-cash`). The field «Громада» of bank payments, its check and
//!   the movement of the settlements with the budget are the module's payment extension
//!   (`crate::extensions::bank_payment`); without the module a payment has no such field;
//! * provides `MinimumTaxLiability`, the МПЗ of a year with the taxes counted as paid
//!   ([`minimum_tax`]; consumers: the profit tax return of `mod-closing` and the return of the
//!   single tax of `mod-fop`);
//! * consumes `AssetUsage`, the disposal of an object's fixed asset ([`asset_usage`]; provider:
//!   `mod-assets`), optional.

pub mod asset_usage;
pub mod budget_payee;
pub mod minimum_tax;

use module_sdk_ledger::ModuleBuilder;

/// Provides the module's ports.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn module_sdk_ledger::ports::BudgetPayee>(budget_payee::LocalTaxPayee);
    m.contribute::<dyn module_sdk_ledger::ports::MinimumTaxLiability>(minimum_tax::Liability);
}
