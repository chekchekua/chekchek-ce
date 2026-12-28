//! `closing.month.keep {org, period}`: the accountant leaves a closed month as it is after an update
//! of the program made its closing give other entries (`crate::accounting::closing::left`). The
//! month stops asking for attention until another update makes the difference another; its entries,
//! its closing document and the lock date stay the same.

use crate::prelude::*;

use super::OrgPeriodInput;
use crate::accounting::closing::trial::leave_as_is;

crate::receipt! {
    /// Result of `closing.month.keep`, which is also its receipt: the month left as it is.
    #[derive(PartialEq, Eq, schemars::JsonSchema)]
    #[schemars(rename = "ClosingMonthKept")]
    pub struct MonthKept {
        pub org: Id,
        pub period: Period,
    }
}

pub struct ClosingMonthKeep;

impl Command for ClosingMonthKeep {
    const EFFECT: crate::usecase::WriteEffect = crate::usecase::WriteEffect::Data;
    const NAME: &'static str = "closing.month.keep";
    /// `RUN` of «Закриття місяця і року», as for closing the month again.
    const ACCESS: crate::usecase::Access = crate::usecase::Access::processor(
        crate::accounting::closing::sections::MONTH_PROCESSOR,
        crate::platform::access::ProcAction::Run,
    );
    const DESCRIPTION: &'static str = "Лишає як є місяць, закритий за попереднім розрахунком";
    /// An unknown organization; a month that is not closed by a former calculation.
    const ERRORS: &'static [crate::usecase::ErrorCode] = &[
        crate::usecase::ErrorCode::NotFound,
        crate::usecase::ErrorCode::Business,
    ];
    const TITLE: Option<&'static str> = Some("Рішення лишити місяць як є[ {period:month}]");
    const WORKFLOW: crate::usecase::Workflow = crate::usecase::Workflow {
        next: &["closing.month.list"],
        ..crate::usecase::Workflow::NONE
    };
    type Input = OrgPeriodInput;
    type Output = MonthKept;

    fn result_schema() -> Option<serde_json::Value> {
        crate::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(&self, input: OrgPeriodInput, ctx: &mut WriteCtx<'_>) -> Result<MonthKept> {
        let (org, period) = (*input.org, *input.period);
        leave_as_is(ctx, &org, period)?;
        Ok(MonthKept { org, period })
    }
}
