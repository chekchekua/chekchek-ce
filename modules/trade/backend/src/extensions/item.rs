//! The mass of one unit of an item, on the core card (`item`, the extension `Of<Item>`), for the
//! gross weight of the goods of a consignment note (`trade.transport_note`, Закон № 2344-III ст. 48
//! ч. 3: «загальна вага, у тому числі з вантажем, та маса брутто»).

use module_sdk_ledger::extension::{Extension, Of};
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{CatalogFields, NoTables};

/// The fields the module adds to the card of an item.
#[derive(CatalogFields, Debug, Clone, PartialEq)]
#[fields(classified)]
pub struct TransportOnItem {
    // protected: «Заповнити» of a consignment note writes the mass into its line; the note posts
    // no entry and no movement
    #[field(
        protected,
        label = "Маса одиниці, кг",
        hint = "Для товарно-транспортної накладної: маса брутто рядка — кількість × маса одиниці"
    )]
    pub weight_kg: Option<Qty>,
}

impl Extension for TransportOnItem {
    type On = Of<Item>;
    type Fields = Self;
    type Tables = NoTables;
}
