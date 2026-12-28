//! Register `assets.output` «Виробіток необоротних активів»: the output of assets depreciated by
//! the production method (П(С)БО 7 п. 26).

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, RegisterRecord};

/// Output of assets depreciated by the production method.
pub const REG_OUTPUT: &str = OutputRecord::CODE;

/// A record of `assets.output`: the output of an asset.
#[derive(RegisterRecord, Debug, Clone, PartialEq)]
#[register(
    code = "assets.output",
    label = "Виробіток необоротних активів",
    turnover
)]
pub struct OutputRecord {
    #[dim(label = "Необоротний актив")]
    pub asset: Ref<FixedAsset>,
    #[resource(label = "Обсяг продукції (робіт)")]
    pub qty: Qty,
}

/// The definition of the register (generated from [`OutputRecord`]).
pub fn def() -> RegisterDef {
    OutputRecord::register_def()
}
