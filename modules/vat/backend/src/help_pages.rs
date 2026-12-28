//! The pages of the help «Можливості програми» the module brings (`docs/help/` of its folder).

use module_sdk_ledger::ModuleBuilder;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.help_page("vat", "ПДВ", include_str!("../../docs/help/12-vat.md"));
}
