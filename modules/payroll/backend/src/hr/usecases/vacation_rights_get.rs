//! `hr.vacationRights.get {org, employee, date}`: an employee's vacation rights on a date by
//! working year and kind: entitled, accrued, opening, used, compensated, balance, and deferred
//! under ч. 1 ст. 12 Закону № 2136-IX. Extends `payroll.vacationBalance.get`.

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;

use crate::hr::model::catalogs::employee::Employee;
use crate::hr::queries::employment::Timeline;
use crate::hr::queries::vacation_rights::{Rights, employee_rights};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct VacationRightsInput {
        org: ["required", "uuid"],
        employee: ["required", "uuid"],
        date: ["required", "date"],
    }
}

pub struct VacationRightsGet;

impl Query for VacationRightsGet {
    const NAME: &'static str = "hr.vacationRights.get";
    /// A method of the «Графік відпусток на рік» processor.
    const ACCESS: Access = Access::processor("hr.vacationPlan", ProcAction::View);
    const DESCRIPTION: &'static str =
        "Права на відпустки працівника за робочими роками і видами на дату";
    const DETAILS: &'static str = "Права на відпустки працівника за робочими роками і видами на дату: належить, нараховано, введено залишком, використано, компенсовано, залишок, відкладено (ч. 1 ст. 12 Закону № 2136-IX).";
    const LABELS: &'static [(&'static str, &'static str)] =
        &[("employee", "Працівник"), ("date", "Дата")];
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = VacationRightsInput;
    type Output = Rights;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: VacationRightsInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<Rights> {
        let emp = Employee::load_opt(ctx, &input.employee)?
            .ok_or_else(|| Error::field("employee", "Працівника не знайдено"))?;
        if emp.org != Some(*input.org) {
            return Err(Error::field(
                "employee",
                "Працівник належить іншій організації",
            ));
        }
        let tl = Timeline::load(ctx, &input.org, &emp)?;
        employee_rights(ctx, &input.org, &emp, &tl, *input.date)
    }
}
