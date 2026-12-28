//! The pages of the help «Можливості програми» the module brings (`docs/help/` of its folder).

use module_sdk_ledger::ModuleBuilder;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.help_page(
        "fop",
        "ФОП: єдиний податок, облік доходів, ЄСВ",
        include_str!("../../docs/help/16-fop.md"),
    );
}
