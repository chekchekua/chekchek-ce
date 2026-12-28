//! `closing.newRules.compare {org, period}`: what the closing of an open month would give by the
//! rules an update of the program brought, when an exported report keeps the month on the former
//! calculation (`crate::accounting::closing::new_rules`). Two dry runs; nothing is saved.

use crate::prelude::*;
use crate::usecase::Trial;

use super::OrgPeriodInput;
use crate::accounting::closing::new_rules::{Difference, compare};

pub struct ClosingNewRulesCompare;

impl Trial for ClosingNewRulesCompare {
    /// The user waits for the figures of the month on the screen (`x-holdsWriter`).
    const CLASS: crate::usecase::TrialClass = crate::usecase::TrialClass::Interactive;
    const NAME: &'static str = "closing.newRules.compare";
    /// It writes nothing: `VIEW` of «Закриття місяця і року», as the preview of a month.
    const ACCESS: crate::usecase::Access = crate::usecase::Access::processor(
        crate::accounting::closing::sections::MONTH_PROCESSOR,
        crate::platform::access::ProcAction::View,
    );
    const DESCRIPTION: &'static str = "Різниця сум закриття за новими правилами";
    const DETAILS: &'static str =
        "Порівнює закриття місяця за попередніми й новими правилами програми; нічого не зберігає.";
    /// An unknown organization; the month already follows the new rules or cannot be previewed.
    const ERRORS: &'static [crate::usecase::ErrorCode] = &[
        crate::usecase::ErrorCode::NotFound,
        crate::usecase::ErrorCode::Business,
    ];
    const WORKFLOW: crate::usecase::Workflow = crate::usecase::Workflow {
        next: &["closing.newRules.apply", "closing.month.close"],
        ..crate::usecase::Workflow::NONE
    };
    type Input = OrgPeriodInput;
    type Output = Difference;

    fn result_schema() -> Option<serde_json::Value> {
        crate::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(&self, input: OrgPeriodInput, ctx: &mut WriteCtx<'_>) -> Result<Difference> {
        compare(ctx, &input.org, *input.period)
    }
}
