//! The registers: their definition, movements and queries

// surface: A code dimension whose values are not an enumeration (`DimFormat`)
pub use engine::registers::DimDef;
// surface: Movements left out of a balance or turnover query
pub use engine::registers::Exclude;
// surface: Query of individual movements
pub use engine::registers::MovementQuery;
// surface: One key of a register: the value of its **first** dimension, optionally narrowed by
// other dimensions
pub use engine::registers::RegKey;
// surface: A movement produced by `DocumentType::post` or a calculator
pub use engine::registers::RegMovement;
// surface: A resource value
pub use engine::registers::ResValue;
// surface: A stored movement (see `ReadCtx::movements`)
pub use engine::registers::StoredMovement;

/// The typed attributes that the VAT of the core reads, and the rule over them
pub mod attrs {
    // surface: The attributes of the register of `T` as its structure; a movement without
    // attributes gives the default (no key)
    pub use engine::platform::ledger::attrs::register_attrs;
    // surface: An attribute structure as JSON
    pub use engine::platform::ledger::attrs::to_value;
    // surface: `attrs` with the attribute `T` under its key
    pub use engine::platform::ledger::attrs::with_attr;
    // surface: An attribute under its own key of `attrs`, on a costing request or a movement of a
    // valued or a settlements register
    pub use engine::platform::ledger::attrs::Attr;
    // surface: The attributes of a register as a whole: the union of the keys its writers put
    // (`deny_unknown_fields`), one structure for every writer and reader of the register
    pub use engine::platform::ledger::attrs::RegisterAttrs;
}

/// `vat_events` holds the VAT events that the VAT accounting of the modules is built from
/// (shipments, payments, returns and the special events
pub mod vat_events {
    // surface: The direction of a VAT event (the dimension `direction` of `vat_events`)
    pub use engine::accounting::registers::vat_events::VatDirection;
    // surface: The event of `vat_events` (the dimension `event`): each value names its norm
    pub use engine::accounting::registers::vat_events::VatEventKind;
    // surface: A record of the register `vat_events`: the amount with VAT, the VAT and the rate (in
    // basis points) of a VAT event per counterparty, contract, direction and event
    pub use engine::accounting::registers::vat_events::VatEventRecord;
    // surface: the fields of a record of the VAT events by name
    pub use engine::accounting::registers::vat_events::VatEventRecordFields;
}
