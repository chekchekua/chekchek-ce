//! The pages of the help «Можливості програми» the module brings (`docs/help/` of its folder).

use module_sdk_ledger::ModuleBuilder;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.help_page(
        "profit-tax",
        "Податок на прибуток",
        include_str!("../../docs/help/13-profit-tax.md"),
    );
    m.help_page(
        "closing",
        "Закриття періоду",
        include_str!("../../docs/help/14-closing.md"),
    );
}
