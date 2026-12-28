//! Who the objects of the module concern, by the profile of the organization.

use module_sdk_ledger::{ProfileFlag, Visibility};

/// A payer of the profit tax: a legal entity on the general system (ПКУ пп. 133.1.1; a payer of the
/// single tax is released from it, пп. 1 п. 297.1).
pub fn profit_tax_payer() -> Visibility {
    Visibility::all([
        Visibility::legal_entity(),
        Visibility::flag(ProfileFlag::GeneralSystem),
    ])
}

/// A resident of Дія Сіті (ПКУ пп. 14.1.282-1, п. 136.8).
pub fn diia_city_resident() -> Visibility {
    Visibility::flag(ProfileFlag::DiiaCityResident)
}
