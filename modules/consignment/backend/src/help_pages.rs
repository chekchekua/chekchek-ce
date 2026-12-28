//! The pages of the help «Можливості програми» the module brings (`docs/help/` of its folder).

use module_sdk_ledger::ModuleBuilder;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.help_page(
        "consignment",
        "Комісія і давальницька сировина",
        include_str!("../../docs/help/27-consignment.md"),
    );
}
