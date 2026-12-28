//! The page of the help «Можливості програми» the module brings.

use module_sdk_ledger::ModuleBuilder;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.help_page(
        "excise",
        "Звіт № 1-ОП: опт алкоголю, тютюну й рідин для електронних сигарет",
        include_str!("../../docs/help/60-excise.md"),
    );
}
