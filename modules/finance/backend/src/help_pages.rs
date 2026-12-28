//! The pages of the help «Можливості програми» the module brings (`docs/help/` of its folder).

use module_sdk_ledger::ModuleBuilder;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.help_page(
        "finance",
        "Кредити, депозити й оренда",
        include_str!("../../docs/help/22-finance.md"),
    );
}
