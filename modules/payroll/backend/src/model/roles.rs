//! The party roles of the module's documents (each with its glossary entry).

use module_sdk_ledger::meta::{PartyRole, PartySide};

/// Страховик: the insurance company the organization pays for the insurance of its people
/// («Страхування працівників»); the settlements are on 654.
pub const INSURER: PartyRole =
    PartyRole::new("INSURER", "Страховик", "ЦКУ, ст. 979 (договір страхування)")
        .on(PartySide::Supplier);
