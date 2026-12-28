//! The pages of the help «Можливості програми» the module brings (`docs/help/` of its folder).

use module_sdk_ledger::ModuleBuilder;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.help_page(
        "sales",
        "Продаж",
        include_str!("../../docs/help/03-sales.md"),
    );
    m.help_page(
        "party-change",
        "Заміна сторони зобов'язання",
        include_str!("../../docs/help/30-party-change.md"),
    );
    m.help_page(
        "contract-settlements",
        "Борги за договорами",
        include_str!("../../docs/help/33-contract-settlements.md"),
    );
    m.help_page(
        "purchases",
        "Закупівля і імпорт",
        include_str!("../../docs/help/04-purchases.md"),
    );
}
