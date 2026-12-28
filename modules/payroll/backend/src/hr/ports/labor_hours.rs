//! The provider of `module_sdk_ledger::ports::LaborHours`: the rows of the posted «Облік часу за
//! об'єктами витрат», the hours worked by the posted timesheets П-5 and the labour costs of the month on 23.

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::Hours;
use module_sdk_ledger::kinds::{Employee, Organization};
use module_sdk_ledger::ports::{LaborCost, LaborHours, LaborHoursRow, PieceWork};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use crate::hr::documents::time_allocation::hours::WorkedHours;
use crate::hr::documents::time_allocation::posted_rows;

/// The hours of the employees kept by «Кадри».
pub struct LaborHoursPort;

impl LaborHours for LaborHoursPort {
    fn rows(
        &self,
        ctx: &dyn PostingReads,
        org: Ref<Organization>,
        period: Period,
    ) -> Result<Vec<LaborHoursRow>> {
        posted_rows(ctx, org, period)
    }

    fn worked(
        &self,
        ctx: &dyn PostingReads,
        org: Ref<Organization>,
        period: Period,
    ) -> Result<BTreeMap<Ref<Employee>, Hours>> {
        Ok(WorkedHours::load(ctx, &org.id(), period)?
            .by_employee()
            .map(|(employee, hours)| (Ref::new(employee), hours))
            .collect())
    }

    fn costs(
        &self,
        ctx: &dyn PostingReads,
        org: Ref<Organization>,
        period: Period,
    ) -> Result<Vec<LaborCost>> {
        crate::payroll::labor_costs(ctx, &org.id(), period)
    }

    fn piece_work(
        &self,
        ctx: &dyn PostingReads,
        org: Ref<Organization>,
        period: Period,
    ) -> Result<PieceWork> {
        crate::payroll::piece_work(ctx, &org.id(), period)
    }
}
