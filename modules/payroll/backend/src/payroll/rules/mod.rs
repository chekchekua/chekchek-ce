//! The rules of the integrity of the payroll, each declared on a template of the rules of the core
//! or, where no template fits, by hand (one file per concept):
//!
//! | file | rules | template |
//! |---|---|---|
//! | [`tax_rates`] | `payroll.pdfo_rate`, `payroll.df4_code_rate` (by income feature), `payroll.military_levy_rate`, `payroll.esv_rate` | Т5 per key over documents (`RateTimesBase::per_key`) |
//! | [`esv_bounds`] | `payroll.esv_base_max`, `payroll.esv_minimum` | Т4 `Bounded` |
//! | [`psp`] | `payroll.psp_conditions` | Т4 `Bounded` |
//! | [`min_wage`] | `payroll.min_wage_floor` | Т4 `Bounded` |
//! | [`coverage`] | `payroll.month_accrued`, `payroll.absences_accrued` | Т6 `CoverageByDeadline` |
//! | [`action_month`] | `payroll.esv_base_by_action_month` | own code |
//! | [`sick_days`] | `payroll.sick_leave_employer_days` | own code |
//! | [`vacation_days`] | `payroll.vacation_days_balance` | Т3-like, by hand |
//! | [`recompute`] | `payroll.taxes_up_to_date`, `payroll.diia_city_conditions_monthly`, `payroll.vacation_reserve_inventory` | Т10 `DocRecompute`, `StepRecompute` |
//! | [`reports`] | `payroll.reports_match_ledger` | Т9 `FormLine` with the filing gate |
//! | [`fee_of_disabled`] | `payroll.esv_fee_of_disabled` | own code |
//! | [`act_payments`] | `payroll.act_paid_to_performer` | own code |
//! | [`df4_persons`] | `payroll.df4_persons_match_ledger` | own code (4ДФ ↔ ГК by person and quarter) |
//! | [`taxes_paid`] | `payroll.payout_taxes_paid` | Т6 `CoverageByDeadline` (the coverage computed with the events) |
//!
//! [`benefit_month`] — the notices of a benefit accrued before the month of its decision.
//! [`disabled_share`] — the notices of the conditions of the ESV rates 5,3 % and 5,5 %.
//! [`former_rules`] — the notices of the payrolls calculated by the rules of an earlier release.
//! [`late_documents`] — the notices of the documents entered after the payroll of their month.
//! [`premiums`] — the notices of the premiums of the medical insurance.
//! [`uncompared_allowances`] — the notice of the top-ups to the minimum wage next to an own allowance.
//!
//! The rules of the closing gate are asked by the step «Перевірка зарплати» (`payroll.check`,
//! [`crate::payroll::closing`]) through `check_rules` — one check, the code of the diagnostic is
//! the rule code.

pub mod act_payments;
pub mod action_month;
pub(crate) mod advance_over_debt;
pub(crate) mod benefit_month;
pub mod coverage;
pub mod df4_persons;
pub(crate) mod disabled_share;
pub mod esv_bounds;
pub mod fee_of_disabled;
pub(crate) mod former_rules;
pub(crate) mod late_documents;
pub mod min_wage;
pub mod notices;
pub(crate) mod premiums;
pub mod psp;
pub mod recompute;
pub mod reports;
pub mod sick_days;
pub mod tax_rates;
pub mod taxes_paid;
pub(crate) mod uncompared_allowances;
pub mod vacation_days;

use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::{Area, CheckCtx};

/// The version the rules of the payroll appear in.
pub(crate) const SINCE: &str = "0.8.0";

/// The upper bound for an area with no end: the whole database.
pub(crate) fn far_future() -> MomentBound {
    MomentBound::end_of_day(dates::OPEN_END)
}

/// Whether month `p` overlaps the area of a check.
pub(crate) fn in_area(area: &Area, p: Period) -> bool {
    area.from.is_none_or(|f| p.last_day() >= f) && area.to.is_none_or(|t| p.first_day() <= t)
}

/// The months of the monthly payroll documents (`payroll.accrual`) posted in the area. Their
/// payroll is computed, so the rules about an employee's month check them (a month not accrued yet
/// is a matter for the rule `payroll.month_accrued`).
pub(crate) fn accrued_months(ctx: &CheckCtx<'_>, org: &Id, area: &Area) -> Result<Vec<Period>> {
    let docs = crate::payroll::calc::PayrollDocs::load(&ctx.read, org, None)?;
    Ok(docs
        .by_period
        .keys()
        .copied()
        .filter(|p| in_area(area, *p))
        .collect())
}

/// The closed months of an organization in the area and the month a running closing closes:
/// the months the rules of the closing gate judge.
pub(crate) fn closing_months(ctx: &CheckCtx<'_>, org: &Id, area: &Area) -> Result<Vec<Period>> {
    Ok(
        module_sdk_ledger::closing::closing_months_in(ctx, org, area)?
            .into_iter()
            .map(|(p, _)| p)
            .collect(),
    )
}

/// Registers the rules (after the registers, the documents and the closing steps they read).
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.rule(tax_rates::PDFO_RATE);
    m.rule(tax_rates::DF4_CODE_RATE);
    m.rule(tax_rates::MILITARY_LEVY_RATE);
    m.rule(tax_rates::ESV_RATE);
    m.rule(fee_of_disabled::FeeOfDisabled);
    m.rule(esv_bounds::ESV_BASE_MAX);
    m.rule(esv_bounds::ESV_MINIMUM);
    m.rule(psp::PSP_CONDITIONS);
    m.rule(min_wage::MIN_WAGE_FLOOR);
    m.rule(coverage::MONTH_ACCRUED);
    m.rule(coverage::ABSENCES_ACCRUED);
    m.rule(action_month::EsvBaseByActionMonth);
    m.rule(sick_days::SickLeaveEmployerDays);
    m.rule(vacation_days::VacationDaysBalance);
    m.rule(recompute::TaxesUpToDate);
    m.rule(recompute::DIIA_CITY_CONDITIONS_MONTHLY);
    m.rule(recompute::VACATION_RESERVE_INVENTORY);
    m.rule(reports::REPORTS_MATCH_LEDGER);
    m.rule(df4_persons::Df4PersonsMatchLedger);
    m.rule(taxes_paid::PAYOUT_TAXES_PAID);
    m.rule(act_payments::ActPaidToPerformer);
    m.rule(act_payments::ActPaidWithinAct);
}
