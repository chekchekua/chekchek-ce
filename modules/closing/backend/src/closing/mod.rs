//! Closing steps of the module: the profit tax and the deferred tax, the reserve for doubtful
//! debts, the year-end adjustments and the overhead without the production module. The general
//! steps (`period_checks` 6, `close_income_expense` 70, `close_profit_tax` 85, `close_79` 90,
//! `final_checks` 99) and the orchestrator belong to the closing of the core
//! (`module_sdk_ledger::closing::steps`), the revaluation of currency (`fx_revaluation` 10) to the
//! service «Валюта» (`module_sdk_ledger::fx`); the steps of other modules (depreciation, costing
//! check, VAT control, payroll check) are registered by those modules. All run in `order`.
//!
//! | order | code | scope |
//! |---|---|---|
//! | 21 | `closing.deferrals` — Дт 23, 91–94 Кт 39 / Дт 69 Кт 70, 71, 73, 74 by the schedules of the deferral objects | every month |
//! | 31 | `closing.labor_allocation` — the labour costs of 23 to the cost objects by hours (off by default) | every month |
//! | 40 | `closing.overhead_allocation` (skipped when the production module distributes 91) | every month |
//! | 41 | `closing.accrued_revenue` — Дт 361 (362) Кт 703 of the revenue earned and not closed by an act | every month |
//! | 42 | `closing.services_cost` — Дт 903 Кт 23 by the object of costs with revenue (skipped with the production module) | every month |
//! | 47 | `closing.capitalization` — Дт 154 Кт 23 of the objects «Капіталізується» | every month |
//! | 46 | `closing.doubtful_debts_reserve` — Дт 944 Кт 38 / Дт 38 Кт 719 | year end (quarter by policy) |
//! | 48 | `closing.provisions` — Дт 92, 93, 94 Кт 472–474 by the accounting policy; Дт 47x Кт 719 by the review | every month |
//! | 80 | `closing.profit_tax` — from the result *before* 98 is closed | quarter end (year by policy) |
//! | 81 | `closing.deferred_tax` — 17 / 54 against 981, full framework only | year end |
//! | 92 | `closing.liabilities_reclassification` — Дт 50x Кт 611 by the repayment schedules | quarter end |
//! | 95 | `closing.close_443_to_441` — Дт 441 (442) Кт 443, Дт 441 Кт 442 | year end |
//! | 96 | `closing.cash_flow_and_equity_checks` — items of forms № 3 and № 4 | year end |
//!
//! Every step declares the accounts it posts to (`posts_to`), which the order rules check.

mod accrued_revenue;
mod annual_counts;
mod capitalization;
mod cash_flow_and_equity_checks;
mod close_443_to_441;
mod deferrals;
mod deferred_tax;
mod dividend_advance_credit;
pub(crate) mod doubtful_debts_reserve;
pub mod inputs;
mod labor_allocation;
mod liabilities_reclassification;
pub(crate) mod links;
mod overhead_allocation;
mod past_year;
mod piece_work;
pub(crate) mod pre_start;
mod profit_tax;
mod provisions;
mod reserve_differences;
mod reserve_notices;
mod revenue_in_progress;
mod services_cost;
pub(crate) mod single_tax_notices;

pub mod print {
    pub mod closing_certificate;
}

use module_sdk_ledger::ModuleBuilder;

pub use deferrals::Deferrals;
pub use deferred_tax::{
    DeferredTax, DeferredTaxComputation, applies as applies_deferred_tax, compute_deferred_tax,
};
pub use doubtful_debts_reserve::{
    DoubtfulDebtsReserve, EXPENSE_ITEM as DOUBTFUL_EXPENSE_ITEM,
    INCOME_ITEM as DOUBTFUL_INCOME_ITEM,
};
// The revaluation of monetary items is a step of the core (`module_sdk_ledger::fx`); its names
// stay reachable here for the policy check and the statements.
pub use crate::domain::profit_tax::percent;
pub use accrued_revenue::AccruedRevenue;
pub use capitalization::Capitalization;
pub use cash_flow_and_equity_checks::CashFlowAndEquityChecks;
pub use close_443_to_441::Close443;
pub use labor_allocation::LaborAllocation;
pub use liabilities_reclassification::{CURRENT_PORTION_RECLASSIFIED, LiabilitiesReclassification};
pub use module_sdk_ledger::fx::{
    FxActivity, FxRevaluation, NON_OPERATING_DEFAULT, NON_OPERATING_POLICY_KEY, fx_activity,
    non_operating_prefixes,
};
pub use overhead_allocation::{OverheadAllocation, overhead_distributed_elsewhere};
pub use profit_tax::{
    AssetTaxDifferences, LargePayerLoss, ProfitTax, ProfitTaxComputation, SingleTaxPurchases,
    asset_tax_differences, compute_profit_tax, reserve_remark, reserve_warnings,
    single_tax_purchases,
};
pub use provisions::{Provisions, RELEASE_ITEM as PROVISION_RELEASE_ITEM};
pub use reserve_differences::{ReserveTaxDifferences, reserve_tax_differences};
pub use services_cost::{PARTIAL_REVENUE, ServicesCost};

/// The markers of the steps of the module (`module_sdk_ledger::closing_step_kind!`):
/// a rule or a step names a step by its marker, not by text.
pub mod steps {
    pub use super::accrued_revenue::AccruedRevenueStep;
    pub use super::capitalization::CapitalizationStep;
    pub use super::cash_flow_and_equity_checks::CashFlowAndEquityChecksStep;
    pub use super::close_443_to_441::Close443Step;
    pub use super::deferrals::DeferralsStep;
    pub use super::deferred_tax::DeferredTaxStep;
    pub use super::doubtful_debts_reserve::DoubtfulDebtsReserveStep;
    pub use super::labor_allocation::LaborAllocationStep;
    pub use super::liabilities_reclassification::LiabilitiesReclassificationStep;
    pub use super::overhead_allocation::OverheadAllocationStep;
    pub use super::profit_tax::ProfitTaxStep;
    pub use super::provisions::ProvisionsStep;
    pub use super::services_cost::ServicesCostStep;
}

/// Registers the steps of the closing module.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.closing_step(Deferrals)
        .closing_step(LaborAllocation)
        .closing_step(OverheadAllocation)
        .closing_step(AccruedRevenue)
        .closing_step(ServicesCost)
        .closing_step(DoubtfulDebtsReserve)
        .closing_step(Capitalization)
        .closing_step(Provisions)
        .closing_step(ProfitTax)
        .closing_step(DeferredTax)
        .closing_step(LiabilitiesReclassification)
        .closing_step(Close443)
        .closing_step(CashFlowAndEquityChecks);
    m.rule(CURRENT_PORTION_RECLASSIFIED);
    inputs::register(m);
    annual_counts::register(m);
    // The print form of the closing document of the core (`month_closing`): a reference to the
    // core, so `m.print_form` and not the handle of a type of the module.
    m.print_form(print::closing_certificate::ClosingCertificate);
}
