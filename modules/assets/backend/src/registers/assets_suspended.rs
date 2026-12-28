//! Register `assets.suspended` «Необоротні активи, амортизацію яких призупинено» (НП(С)БО 7 п. 29
//! абз. 4; ПКУ пп. 138.3.1 абз. 1, 3).

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::attrs::Attr;
use module_sdk_ledger::typed::{Ref, RegisterRecord};
use serde::{Deserialize, Serialize};

/// Register of the assets in use whose depreciation is suspended. It records +1 when an asset is
/// sent to reconstruction, modernization, completion, additional equipment or conservation («Зміна
/// стану необоротного активу»), and −1 when it is fit for use again (the return of the same
/// document, «Поліпшення (модернізація)») or leaves use (a disposal, a reclassification to held for
/// sale). The asset stays in `assets.in_use`: it is still on the balance sheet in its account, only
/// its depreciation stops.
pub const REG_SUSPENDED: &str = SuspendedRecord::CODE;

/// A record of `assets.suspended`: the asset and the number of objects (1).
#[derive(RegisterRecord, Debug, Clone, PartialEq)]
#[register(
    code = "assets.suspended",
    label = "Необоротні активи, амортизацію яких призупинено",
    balance
)]
pub struct SuspendedRecord {
    #[dim(label = "Необоротний актив")]
    pub asset: Ref<FixedAsset>,
    #[resource(label = "Кількість об'єктів")]
    pub count: i64,
}

impl SuspendedRecord {
    /// One object of the asset.
    pub fn one(asset: Ref<FixedAsset>) -> Self {
        SuspendedRecord { asset, count: 1 }
    }
}

/// Why the asset is not used, an attribute of its suspension: the kind code of «Зміна стану
/// необоротного активу».
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(transparent)]
#[repr(transparent)]
pub struct SuspensionKind(pub String);

impl Attr for SuspensionKind {
    const KEY: &'static str = "kind";
}

impl SuspensionKind {
    /// The suspension of `asset` for the reason `kind` (a document kind code).
    pub fn receipt(asset: Ref<FixedAsset>, kind: &str) -> RegMovement {
        SuspendedRecord::one(asset)
            .receipt()
            .with(&SuspensionKind(kind.to_string()))
    }

    /// The kind of the stored suspension `m`. Every suspension is written with its kind, so one
    /// without it is an error.
    pub fn of(m: &StoredMovement) -> Result<String> {
        match m.attr::<SuspensionKind>()? {
            Some(SuspensionKind(kind)) => Ok(kind),
            None => Err(Error::internal(format!(
                "призупинення амортизації записано без позначки «{}»",
                Self::KEY
            ))),
        }
    }
}

/// The definition of the register (generated from [`SuspendedRecord`]).
pub fn def() -> RegisterDef {
    SuspendedRecord::register_def()
}
