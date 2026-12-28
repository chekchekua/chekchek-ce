//! The number of a storage place on the card of a warehouse: section III of the report № 1-ОП lists
//! the goods left by it (наказ Мінфіну № 641, Порядок, розд. V п. 3).

use module_sdk_ledger::extension::{Extension, Of};
use module_sdk_ledger::kinds::Warehouse;
use module_sdk_ledger::typed::{CatalogFields, NoTables};

/// The field the module adds to the card of a warehouse.
#[derive(CatalogFields, Debug, Clone, PartialEq)]
pub struct StoragePlace {
    #[field(
        label = "Номер місця зберігання підакцизних товарів",
        hint = "Індивідуальний номер у Єдиному реєстрі місць зберігання — для розділу III звіту № 1-ОП. Для магазину не потрібен"
    )]
    pub excise_place_number: Option<String>,
}

impl Extension for StoragePlace {
    type On = Of<Warehouse>;
    type Fields = Self;
    type Tables = NoTables;
}
