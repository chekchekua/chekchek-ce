//! The registers of this module that a disposal by another module moves (`Cap::AssetDisposal`). The
//! return of a finance lease object (`finance.lease_return`) disposes of the fixed asset through
//! the port of the module (`module_sdk_ledger::ports::AssetDisposals`,
//! [`crate::ports::DisposalsPort`]), which writes the usage, the tax register and the end of a
//! suspension of the asset. The module that owns the registers grants them to every type with the
//! capability (`engine.movement_register_granted`: the owner of a type of another module cannot
//! name them);
//! `assets.disposal` declares them itself.

use module_sdk_ledger::caps::refs;
use module_sdk_ledger::extension::{Extension, RegisterKey};
use module_sdk_ledger::typed::{ByCap, NoFields, NoTables};

use crate::registers::{InUseRecord, SuspendedRecord, TaxRecord};

/// Grants the registers of a disposal to the documents with `Cap::AssetDisposal`.
pub struct DisposalRegisters;

impl Extension for DisposalRegisters {
    type On = ByCap<refs::AssetDisposal>;
    type Fields = NoFields;
    type Tables = NoTables;
    const MOVES: &'static [RegisterKey] = &[
        RegisterKey::of::<InUseRecord>(),
        RegisterKey::of::<TaxRecord>(),
        RegisterKey::of::<SuspendedRecord>(),
    ];
}
