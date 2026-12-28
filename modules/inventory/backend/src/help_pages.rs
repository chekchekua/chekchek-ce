//! The pages of the help «Можливості програми» the module brings (`docs/help/` of its folder).

use module_sdk_ledger::ModuleBuilder;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.help_page(
        "inventory",
        "Склад і собівартість",
        include_str!("../../docs/help/05-inventory.md"),
    );
    m.help_page(
        "identified-cost",
        "Ідентифікована собівартість",
        include_str!("../../docs/help/29-identified-cost.md"),
    );
}
