//! The module's registers: the information register of the exports of payment instructions to a
//! client-bank ([`bank_payment_export`]). The money itself moves in the core's `cash` register
//! (`module_sdk_ledger::cash`), and the advances in `accountable`
//! (`module_sdk_ledger::accountable`).
//!
//! One file per register, with its code and description.

pub mod bank_payment_export;

/// Registers the registers of the module.
pub(crate) fn register(m: &mut module_sdk_ledger::ModuleBuilder<'_>) {
    m.register(bank_payment_export::def());
}
