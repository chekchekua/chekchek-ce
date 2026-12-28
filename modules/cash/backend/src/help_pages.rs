//! The pages of the help «Можливості програми» the module brings (`docs/help/` of its folder).

use module_sdk_ledger::ModuleBuilder;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.help_page(
        "cash",
        "Банк і каса, валюта",
        include_str!("../../docs/help/08-cash.md"),
    );
}
