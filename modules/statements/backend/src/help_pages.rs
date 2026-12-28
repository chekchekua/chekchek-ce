//! The pages of the help «Можливості програми» the module brings (`docs/help/` of its folder).

use module_sdk_ledger::ModuleBuilder;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.help_page(
        "statements",
        "Фінансова звітність",
        include_str!("../../docs/help/15-statements.md"),
    );
    m.help_page(
        "statistics",
        "Статистична звітність (Держстат)",
        include_str!("../../docs/help/28-statistics.md"),
    );
}
