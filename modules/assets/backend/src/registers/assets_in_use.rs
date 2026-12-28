//! Register `assets.in_use` «Необоротні активи в експлуатації».

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::attrs::Attr;
use module_sdk_ledger::typed::{Ref, RegisterRecord};
use serde::{Deserialize, Serialize};

/// Register of assets in use: +1 at commissioning (or opening balances), −1 at disposal.
pub const REG_IN_USE: &str = InUseRecord::CODE;

/// A record of `assets.in_use`: the asset and the number of objects (1). The definition of the
/// register is generated from it.
#[derive(RegisterRecord, Debug, Clone, PartialEq)]
#[register(
    code = "assets.in_use",
    label = "Необоротні активи в експлуатації",
    balance
)]
pub struct InUseRecord {
    #[dim(label = "Необоротний актив")]
    pub asset: Ref<FixedAsset>,
    #[resource(label = "Кількість об'єктів")]
    pub count: i64,
}

impl InUseRecord {
    /// One object of the asset.
    pub fn one(asset: Ref<FixedAsset>) -> Self {
        InUseRecord { asset, count: 1 }
    }
}

/// The date an asset was put into use, an attribute of its receipt into the register (for the
/// opening balances, the date entered in the document, not the date of the document).
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(transparent)]
#[repr(transparent)]
pub struct CommissionedOn(pub Date);

impl Attr for CommissionedOn {
    const KEY: &'static str = "commissionedOn";
}

impl CommissionedOn {
    /// The receipt of `asset` into use on this date.
    pub fn receipt(self, asset: Ref<FixedAsset>) -> RegMovement {
        InUseRecord::one(asset).receipt().with(&self)
    }

    /// The date of the stored receipt `m` dated `movement`. A receipt of an older format carries no
    /// date, so it is that of the movement; a damaged date is an error.
    pub fn of(m: &StoredMovement, movement: Date) -> Result<Date> {
        Ok(match m.attr::<CommissionedOn>()? {
            Some(CommissionedOn(date)) => date,
            None => movement,
        })
    }
}

/// The definition of the register (generated from [`InUseRecord`]).
pub fn def() -> RegisterDef {
    InUseRecord::register_def()
}
