//! `payroll.employee.list {org, date?}`: an organization's employees with their employment state on
//! a date, according to HR orders (hire, transfer, dismissal).

use module_sdk_ledger::access::CatAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;

use crate::payroll::queries::employees::{EmployeeState, employees};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct EmployeesInput {
        org: ["required", "uuid"],
        date: "date",
    }
}

pub struct EmployeeList;

impl Query for EmployeeList {
    const NAME: &'static str = "payroll.employee.list";
    /// Employees' personal data: access to the card comes from «Кадри» and «Зарплата», not from
    /// «Довідники».
    const ACCESS: Access = Access::cat::<module_sdk_ledger::kinds::Employee>(CatAction::Read);
    const DESCRIPTION: &'static str =
        "Працівники організації зі станом на дату (за кадровими наказами)";
    const LABELS: &'static [(&'static str, &'static str)] = &[("date", "Дата стану")];
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = EmployeesInput;
    type Output = Vec<EmployeeState>;
    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: EmployeesInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<Vec<EmployeeState>> {
        employees(ctx, &input.org, input.date.map(Valid::into_inner))
    }
}
