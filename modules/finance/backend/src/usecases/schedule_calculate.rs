//! `finance.schedule.calculate {contract | terms, date?, mode?}`: a payment schedule from the terms
//! of a contract (the card's «Розрахувати графік» button), or a new schedule of a contract from its
//! state on a date. Writes nothing.

use crate::documents::finance_schedule::{ScheduleDoc, ScheduleMode};
use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;

use crate::queries::schedule::{ScheduleOut, build_schedule};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct ScheduleBuildInput {
        contract: ["uuid"],
        terms: "object",
        date: ["date"],
        mode: {"one_of": ScheduleMode},
    }
    by_metadata { terms: crate::model::terms::TermsSchema }
}

pub struct ScheduleCalculate;

impl Query for ScheduleCalculate {
    const NAME: &'static str = "finance.schedule.calculate";
    /// The calculation of the form «Графік платежів»: `READ` of the type (the baseline of the
    /// access plan).
    const ACCESS: Access = Access::doc::<ScheduleDoc>(DocAction::Read);
    const DESCRIPTION: &'static str =
        "Розрахунок графіка платежів без запису: за умовами (terms) або за договором на дату";
    const LABELS: &'static [(&'static str, &'static str)] = &[
        ("contract", "Договір"),
        ("terms", "Умови договору"),
        ("date", "Дата"),
        ("mode", "Новий графік після дострокового погашення"),
    ];
    /// No such contract (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = ScheduleBuildInput;
    type Output = ScheduleOut;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: ScheduleBuildInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<ScheduleOut> {
        build_schedule(
            ctx,
            input.contract.as_deref(),
            input.terms.as_ref(),
            input.date.map(Valid::into_inner),
            input.mode.map(|m| m.get()),
        )
    }
}
