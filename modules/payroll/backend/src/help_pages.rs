//! The pages of the help «Можливості програми» the module brings (`docs/help/` of its folder).

use module_sdk_ledger::ModuleBuilder;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.help_page("hr", "Кадри", include_str!("../../docs/help/10-hr.md"));
    m.help_page(
        "payroll",
        "Зарплата",
        include_str!("../../docs/help/11-payroll.md"),
    );
    m.help_page(
        "diia-city",
        "Дія Сіті: резидент — зарплата, гіг-контракти, ПнВК, ПДВ",
        include_str!("../../docs/help/26-diia-city.md"),
    );
}
