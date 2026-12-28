//! The month whose payroll accrues the benefit of a sick leave.
//!
//! The employer decides on the benefit (ч. 3 ст. 22 Закону № 1105-XIV) and pays it «у найближчий
//! після дня призначення допомоги строк, установлений для виплати заробітної плати» (п. 1 ч. 2
//! ст. 24); the leaf is only the ground for the decision (ч. 1 ст. 23), which may be a refusal
//! (ч. 1 ст. 24). So the income arises in the month of the decision. The days, the average and the
//! salary stay in the months of the illness.

use chrono::NaiveDate;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::acts_on;

use crate::domain::text::fmt_date;
use crate::hr::Absence;
use crate::model::changed_rules::SICK_PAY_BY_ASSIGNMENT;

/// The month whose payroll accrues the benefit of `leave` ([`accrual_month_of`]).
pub(crate) fn accrual_month(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    leave: &Absence,
) -> Result<Period> {
    accrual_month_of(ctx, org, leave.to, leave.assigned)
}

/// The month of the decision `assigned` on the benefit of a leaf closed on `closed_on`; the month
/// the leaf is closed in when the decision has no date, is not later, or belongs to the former
/// rule.
pub(crate) fn accrual_month_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    closed_on: NaiveDate,
    assigned: Option<NaiveDate>,
) -> Result<Period> {
    let closed = Period::of(closed_on);
    let Some(assigned) = later_month(closed_on, assigned).map(Period::of) else {
        return Ok(closed);
    };
    let acts = acts_on(ctx, org, &SICK_PAY_BY_ASSIGNMENT, closed.last_day())?;
    Ok(if acts { assigned } else { closed })
}

/// The date of the decision `assigned` in a month after the one the leaf is closed in.
fn later_month(closed_on: NaiveDate, assigned: Option<NaiveDate>) -> Option<NaiveDate> {
    assigned.filter(|day| Period::of(*day) > Period::of(closed_on))
}

/// Says on the rows of `leave` why the payroll of a later month accrues them.
pub(super) fn assignment_note(leave: &Absence, month: Period) -> String {
    match later_month(leave.to, leave.assigned) {
        Some(day) if Period::of(day) == month => {
            format!("; допомогу призначено {}", fmt_date(day))
        }
        Some(_) | None => String::new(),
    }
}
