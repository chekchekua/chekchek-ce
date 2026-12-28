//! Who sees the types of the module: single tax payers (a FOP or a legal entity of the 3rd group),
//! individual entrepreneurs, legal entities on the single tax.

use module_sdk_ledger::prelude::*;

/// Visible for whoever pays the taxes of the module: a FOP of any system, a legal entity of the 3rd
/// group.
pub fn for_payers() -> Visibility {
    Visibility::any([
        Visibility::fop(),
        Visibility::flag(module_sdk_ledger::ProfileFlag::SingleTax1),
        Visibility::flag(module_sdk_ledger::ProfileFlag::SingleTax2),
        Visibility::flag(module_sdk_ledger::ProfileFlag::SingleTax3),
    ])
}

/// Visible for the payers of the single tax on the date (a FOP or a legal entity of the 3rd group).
/// A FOP on the general system has no income limit, no book of income and no declaration of the
/// single tax; the declaration due after a change of the system is opened from its line of the tax
/// calendar.
pub fn for_single_tax() -> Visibility {
    Visibility::single_tax()
}

/// Visible for a FOP on the single tax.
pub fn for_fop_single_tax() -> Visibility {
    Visibility::all([for_fop(), for_single_tax()])
}

/// Visible for individual entrepreneurs only.
pub fn for_fop() -> Visibility {
    Visibility::fop()
}

/// A FOP on the general system (п. 177 ПКУ).
pub fn for_fop_general() -> Visibility {
    Visibility::all([
        for_fop(),
        Visibility::flag(module_sdk_ledger::ProfileFlag::GeneralSystem),
    ])
}

/// Visible for a FOP of groups 1–2 without employees, for the tax holiday and the release for an
/// illness (п. 295.5 ПКУ: «платники єдиного податку першої і другої груп, які не використовують
/// працю найманих осіб»).
pub fn for_fop_groups_1_2_alone() -> Visibility {
    Visibility::all([
        for_fop(),
        Visibility::any([
            Visibility::flag(module_sdk_ledger::ProfileFlag::SingleTax1),
            Visibility::flag(module_sdk_ledger::ProfileFlag::SingleTax2),
        ]),
        Visibility::flag(module_sdk_ledger::ProfileFlag::HasEmployees).not(),
    ])
}

/// Visible for legal entities on the single tax.
pub fn for_legal_single() -> Visibility {
    Visibility::all([
        Visibility::legal_entity(),
        Visibility::flag(module_sdk_ledger::ProfileFlag::SingleTax3),
    ])
}

/// 3rd group payers: a FOP of the 3rd group or a legal entity on the single tax (a legal entity can
/// only be in the 3rd group, пп. 3 п. 291.4 ПКУ). They file a quarterly declaration, cumulative
/// from 1 January (п. 294.1, 296.7 ПКУ).
pub fn for_group_3() -> Visibility {
    Visibility::flag(module_sdk_ledger::ProfileFlag::SingleTax3)
}

/// A FOP of the 3rd group: the declaration F0103309.
pub fn for_fop_group_3() -> Visibility {
    Visibility::all([for_fop(), for_group_3()])
}

/// A FOP of groups 1–2: the fixed single tax, the annual declaration F0103407 (п. 294.1, 296.2
/// ПКУ).
pub fn for_fop_groups_1_2() -> Visibility {
    Visibility::all([
        for_fop(),
        Visibility::any([
            Visibility::flag(module_sdk_ledger::ProfileFlag::SingleTax1),
            Visibility::flag(module_sdk_ledger::ProfileFlag::SingleTax2),
        ]),
    ])
}
