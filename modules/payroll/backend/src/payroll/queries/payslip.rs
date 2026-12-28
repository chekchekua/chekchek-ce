//! The payslip of an employee for a month: the read model of `payroll.payslip.get` (the report
//! `payroll.payslip`).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use crate::payroll::reports::payslip::{Payslip, PayslipParams};

/// The payslip report of an employee for a month (`payroll.payslip.get`).
pub fn payslip(
    read: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    employee: Ref<module_sdk_ledger::kinds::Employee>,
) -> Result<ReportResult> {
    Payslip.run(read, &PayslipParams::of(*org, period, employee).to_value())
}
