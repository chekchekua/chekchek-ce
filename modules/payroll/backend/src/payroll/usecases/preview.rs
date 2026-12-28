//! `payroll.preview {org, period, firstHalf?}`: a month's payroll document filled as
//! `payroll.calculate` would save it, without writing anything.

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::{ErrorCode, Trial};

use crate::payroll::calc::fill::{MonthPayroll, preview};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct PreviewInput {
        org: ["required", "uuid"],
        period: ["required", "period"],
        firstHalf: [{"default": false}, "boolean"],
    }
}

pub struct Preview;

impl Trial for Preview {
    /// One month's payroll that the user is waiting for (`x-holdsWriter`).
    const CLASS: module_sdk_ledger::usecase::TrialClass =
        module_sdk_ledger::usecase::TrialClass::Interactive;
    const NAME: &'static str = "payroll.preview";
    /// The screen «Розрахувати зарплату» without a record.
    const ACCESS: Access = Access::processor("payroll.calculate", ProcAction::View);
    const DESCRIPTION: &'static str = "Попередній розрахунок зарплати за місяць без запису";
    const RULES: &'static [&'static str] = crate::payroll::explain::ACCRUAL_RULES;
    const DETAILS: &'static str = "Заповнює документ «Нарахування зарплати» місяця (з firstHalf — «Нарахування за першу половину місяця») так само, як payroll.calculate, але нічого не записує: результат — незаписана форма, яку можна змінити й записати doc.save.";
    const HINTS: &'static [(&'static str, &'static str)] = &[(
        "firstHalf",
        "true — аванс: нарахування за першу половину місяця",
    )];
    const SINCE: &'static str = module_sdk_ledger::usecase::API_NEXT;
    const WORKFLOW: module_sdk_ledger::usecase::Workflow = module_sdk_ledger::usecase::Workflow {
        next: &["payroll.calculate", "doc.save"],
        ..module_sdk_ledger::usecase::Workflow::NONE
    };
    /// No employee worked in the month (`NO_STAFF`; `NOT_HIRED`: who is not hired).
    const ERRORS: &'static [ErrorCode] = &[
        ErrorCode::Business,
        ErrorCode::Refused("NO_STAFF"),
        ErrorCode::Refused("NOT_HIRED"),
    ];
    type Input = PreviewInput;
    type Output = Value;

    /// The unsaved payroll document as `doc.new` returns a draft.
    fn result_schema() -> Option<Value> {
        module_sdk_ledger::schema::envelope("Document")
    }

    fn execute(&self, input: PreviewInput, ctx: &mut WriteCtx<'_>) -> Result<Value> {
        // A dry run: whatever the filling writes is rolled back, and the result is the unsaved
        // document.
        preview(
            ctx,
            &MonthPayroll {
                org: *input.org,
                period: *input.period,
                first_half: input.first_half,
            },
        )
    }
}
