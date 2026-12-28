//! A purchase received straight into a store at sale prices. This is the extension
//! `ByCap<StoreReceipt>` of every purchase that may be received into a store, not of every purchase
//! from a supplier: «Надходження ОЗ» never receives into a store. The purchase moves the store's
//! goods at sale prices and records the new retail price through the module's port
//! (`module_sdk_ledger::stock::RetailPricing`, `crate::ports`). The extension only declares the
//! store registers that the purchase types write: it has no fields and no behavior.

use module_sdk_ledger::caps::refs::StoreReceipt;
use module_sdk_ledger::extension::{Extension, RegisterKey};
use module_sdk_ledger::typed::{ByCap, NoFields, NoTables};

use crate::registers::retail_prices::RetailPriceRecord;
use crate::registers::retail_stock::RetailStockRecord;

/// The store registers written by a purchase that is received into a store. `retail.stock` joins
/// the `related` of the types with `Cap::StoreReceipt` (`engine.movement_register_granted`). The
/// new retail price of the purchase is recorded through the port (`StoreReceipt::record_price`) in
/// the register of shop prices (`engine.info_written_by_owner`).
pub struct StoreOfPurchase;

impl Extension for StoreOfPurchase {
    type On = ByCap<StoreReceipt>;
    type Fields = NoFields;
    type Tables = NoTables;
    const MOVES: &'static [RegisterKey] = &[
        RegisterKey::of::<RetailStockRecord>(),
        RegisterKey::info::<RetailPriceRecord>(),
    ];
}
