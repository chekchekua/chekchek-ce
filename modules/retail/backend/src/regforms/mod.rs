//! The excise return of a shop: «Декларація з акцизного податку» J0209514 (a legal entity) and
//! F0209514 (an entrepreneur) with додаток 5, from the register `retail.excise`.

mod cells;
mod excise_return;

use module_sdk_ledger::ModuleBuilder;

/// Registers the tax forms.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    excise_return::register(m);
}
