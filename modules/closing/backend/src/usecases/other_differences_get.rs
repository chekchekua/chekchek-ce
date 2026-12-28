//! `profitTax.otherDifferences.get {org, year}`: the amounts of the deferred tax for the temporary
//! differences that the program does not compute, in force on 31 December (НП(С)БО 17 п. 7, 8).

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;

use super::OrgYearInput;
use crate::queries::other_tax_differences::{OtherDifferencesState, other_differences_state};

pub struct OtherDifferencesGet;

impl Query for OtherDifferencesGet {
    const NAME: &'static str = "profitTax.otherDifferences.get";
    /// The regime dialog on the closing screen needs `VIEW` of «Закриття місяця і року».
    const ACCESS: Access = Access::processor("closing.month", ProcAction::View);
    const DESCRIPTION: &'static str = "Інші тимчасові різниці на 31 грудня року: суми відстроченого податку, яких програма не рахує";
    /// An unknown organization.
    const ERRORS: &'static [module_sdk_ledger::usecase::ErrorCode] =
        &[module_sdk_ledger::usecase::ErrorCode::NotFound];
    const DETAILS: &'static str = "Суми відстроченого податкового активу (17) і зобов'язання (54) за різницями, яких програма не рахує. Відповідь називає рік, для якого їх введено: якщо він раніший за вказаний, суми перенесено (НП(С)БО 17 п. 7, 8).";
    type Input = OrgYearInput;
    type Output = OtherDifferencesState;
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(&self, input: OrgYearInput, ctx: &ReadCtx<'_>) -> Result<OtherDifferencesState> {
        let year = super::check_year(input.year)?;
        super::require_org(ctx, &input.org)?;
        other_differences_state(ctx, &input.org, year.get())
    }
}
