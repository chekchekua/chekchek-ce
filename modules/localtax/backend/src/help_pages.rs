//! The pages of the help «Можливості програми» the module brings (`docs/help/` of its folder).

use module_sdk_ledger::ModuleBuilder;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.help_page(
        "localtax",
        "Місцеві податки, плата за землю, екоподаток і рентна плата",
        include_str!("../../docs/help/24-localtax.md"),
    );
}
