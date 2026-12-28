//! `assets.depreciationSchedule.get {asset, date?}` — the planned depreciation by months over the useful life, in
//! accounting and tax terms.

use module_sdk_ledger::access::CatAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;
use module_sdk_ledger::usecase::Target;

use super::card_get::AssetDateInput;
use crate::queries::schedule::{Schedule, schedule};

pub struct DepreciationScheduleGet;

impl Query for DepreciationScheduleGet {
    const NAME: &'static str = "assets.depreciationSchedule.get";
    /// Reading the depreciation schedule of an asset needs `READ` on its card (the baseline of the
    /// access plan).
    const ACCESS: Access = Access::catalog(CatAction::Read, Target::Id("asset"));
    const DESCRIPTION: &'static str =
        "Плановий графік амортизації (бухгалтерський і податковий облік)";
    /// No such asset (1004); no schedule for a low-value asset, an asset held for sale or
    /// disposed, an asset without a cost (1006).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound, ErrorCode::Business];
    /// A fast read: the card, the movements of the asset by its key, the entries of the
    /// asset by the index of the subconto and the balances from the folds.
    type Speed = module_sdk_ledger::usecase::Fast;
    type Input = AssetDateInput;
    type Output = Schedule;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: AssetDateInput,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
    ) -> Result<Schedule> {
        schedule(ctx, &input.asset, input.date.map(Valid::into_inner))
    }
}
