//! The licence of a buyer of excisable goods on its card: графи 8.1, 8.2 and 8.3 of the report
//! № 1-ОП part the sales by it (наказ Мінфіну № 641, Порядок, розд. III п. 7).

use module_sdk_ledger::extension::{Extension, Of};
use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::typed::{CatalogFields, NoTables};

use crate::model::licences::BuyerLicence;

/// The fields the module adds to the card of a counterparty.
#[derive(CatalogFields, Debug, Clone, PartialEq)]
pub struct LicenceOfBuyer {
    #[field(
        label = "Ліцензія на підакцизні товари",
        hint = "Для звіту № 1-ОП: яку ліцензію має покупець алкоголю, тютюну чи рідин для електронних сигарет. Від цього залежить графа 8.1, 8.2 чи 8.3. Якщо ви не торгуєте ними оптом, не заповнюйте"
    )]
    pub excise_licence: Option<BuyerLicence>,
}

impl Extension for LicenceOfBuyer {
    type On = Of<Counterparty>;
    type Fields = Self;
    type Tables = NoTables;
}
