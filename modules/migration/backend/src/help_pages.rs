//! The pages of the help «Можливості програми» the module brings (`docs/help/` of its folder).

use module_sdk_ledger::ModuleBuilder;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.help_page(
        "migration",
        "Перенесення даних з BAS/1С",
        include_str!("../../docs/help/25-migration.md"),
    );
}
