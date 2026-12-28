//! What the module adds to the objects it does not own: one file per target.
//!
//! * [`expense_item`] — the attributes of a cost article on the card of an expense item of the
//!   core.

pub mod expense_item;

use module_sdk_ledger::ModuleBuilder;

/// Registers the extensions.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.derive_rule(
        expense_item::TYPICAL_RULE,
        module_sdk_ledger::meta::derived::or_gone(expense_item::derive_typical),
    );
    m.extend::<expense_item::ArticleAttrsOfExpenseItem>();
}
