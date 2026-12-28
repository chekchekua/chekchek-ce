//! Closing module: the profit tax (quarterly or yearly depending on [`queries::profit_tax_regime`],
//! the return J0100130 with the appendices РІ and ДІЯ), the tax on withdrawn capital of a Дія Сіті
//! resident, the reserve for doubtful debts, deferred taxes, the year-end adjustments, and overhead
//! when there is no production module. The layout and the list of what the module registers are in
//! `README.md` of the crate.
//!
//! The closing orchestrator, the system document `month_closing`, the impact report and the general
//! steps belong to the core (`module_sdk_ledger::closing`). The financial statements are in the
//! module `mod-statements`, which provides the income statement that the profit tax starts from (the
//! port `module_sdk_ledger::ports::IncomeStatementTotals`).
//!
//! * [`model`]: the policy section `closing` and the module's own tables; [`registers`]: the
//!   register of the tax on withdrawn capital with its rule;
//! * [`documents`]: `closing.doubtful_debt_assessment`, `closing.loan_schedule`,
//!   `closing.capital_withdrawal` with their print forms;
//! * [`closing`]: the steps 40, 46, 80, 81, 92, 95, 96, the fingerprint inputs, the VAT return in
//!   the snapshot of a closed month, the print form of `month_closing`;
//! * [`domain`]: pure tax arithmetic; [`queries`]: the capital tax, the profit tax regime, tax
//!   losses;
//! * [`reports`] with their print forms, [`regforms`] (J0100130), [`usecases`] (`closing.*`),
//!   [`ports`] (the return for the statements, the income statement from them), [`setup`]
//!   (seeders), the menu (`sections`).
#![forbid(unsafe_code)]
#![deny(clippy::float_arithmetic)]
#![cfg_attr(
    test,
    allow(
        clippy::as_conversions,
        clippy::wildcard_enum_match_arm,
        clippy::string_slice,
        clippy::let_underscore_must_use,
        reason = "the `#[cfg(test)]` modules (X1-c): the rules guard the production code, which \
                  the build without `test` checks; clippy.toml exempts unwrap/expect/panic there"
    )
)]

pub mod closing;
pub mod documents;
pub mod domain;
pub mod extensions;
mod help_pages;
pub mod model;
pub mod ports;
pub mod print;
pub mod queries;
pub mod regforms;
pub mod registers;
pub mod reports;
pub mod review;
pub mod rules;
mod sections;
pub mod setup;
pub mod usecases;

use module_sdk_ledger::closing::applicability;
use module_sdk_ledger::prelude::*;

module_sdk_ledger::sdk_requirement!(pub SDK = "2.x");

/// The `closing` module.
pub struct ClosingModule;

impl Module for ClosingModule {
    /// Requires the income statement of the financial statements (the profit tax starts from the
    /// result before tax); uses the port of the financial contracts (current portions) when one is
    /// provided. The module's methods are `profitTax.*` (`closing.*` is the core's orchestrator).
    fn manifest(&self) -> module_sdk_ledger::Manifest {
        module_sdk_ledger::Manifest::new(model::MODULE, "Закриття періоду")
            .applies_to_all("закриття періоду веде кожна організація")
            .version(env!("CARGO_PKG_VERSION"))
            .summary("Податок на прибуток і ПнВК (profitTax.*), річні коригування, журнал закриття; закриття місяця й року — closing.* ядра")
            // The text explains why the module has no api.guide recipe and where an agent should
            // look instead (D13).
            .without_guide("закриття місяця й року — рецепти ядра close_month, month_status; податок на прибуток — api.module closing: profitTax.declaration.get")
            .report_group(module_sdk_ledger::closing::REPORT_GROUP)
            .uses::<dyn module_sdk_ledger::ports::DebtSettlement>()
            .uses::<dyn module_sdk_ledger::ports::DividendPayments>()
            .uses::<dyn module_sdk_ledger::ports::AidPayments>()
            .uses::<dyn module_sdk_ledger::ports::AccountableDeadlines>()
            .requires::<dyn module_sdk_ledger::ports::IncomeStatementTotals>()
            // The tax differences of the non-current assets (assets) and the VAT return in the
            // reports of the closing (vat), when they are in the build.
            .uses::<dyn module_sdk_ledger::ports::AssetTaxes>()
            // The minimum tax liability of agricultural land (localtax): line 06.2 МПЗ.
            .uses::<dyn module_sdk_ledger::ports::MinimumTaxLiability>()
            .uses::<dyn module_sdk_ledger::ports::VatReturn>()
            // The distribution of 91 by the production module: without it the step
            // `closing.overhead_allocation` allocates the overhead itself.
            .uses::<dyn module_sdk_ledger::ports::OverheadDistributor>()
            // The hours by cost object and the labour costs of the payroll module, for the step
            // `closing.labor_allocation`.
            .uses::<dyn module_sdk_ledger::ports::LaborHours>()
            // The counts of the work in progress for the step `closing.services_cost`: the module's
            // own «Інвентаризація незавершених послуг» and those of the production module, when it
            // is in the build.
            .gathers::<dyn module_sdk_ledger::ports::WipCount>()
            // The services sold with the income on 713 or 719, for the step
            // `closing.accrued_revenue`.
            .uses::<dyn module_sdk_ledger::ports::ServiceIncome>()
            // What the enterprise counts before its annual statements, by the modules that keep it,
            // and the debts past the limitation period for the count of the settlements.
            .gathers::<dyn module_sdk_ledger::ports::InventoryCounts>()
            .uses::<dyn module_sdk_ledger::ports::DebtLimitation>()
            .uses::<dyn module_sdk_ledger::ports::CashFlowMethod>()
            // `profitTax` stays a prefix, not an area, because an area changes `api.module` and
            // `x-area` of `rpc.discover`. Its label in `x-namespaces` is the module's.
            .rpc_label(
                "profitTax",
                "Податок на прибуток і на виведений капітал",
            )
            // Its closing steps are the accounting of a legal entity (Закон № 996-XIV applies to
            // legal entities, ст. 2 ч. 1).
            .steps_apply(
                module_sdk_ledger::Visibility::legal_entity(),
                applicability::LEGAL_ENTITY,
            )
    }

    /// The folders are registered in this order so that every registry keeps its order.
    fn register(&self, m: &mut ModuleBuilder<'_>) {
        help_pages::register(m);
        setup::contributions::contribute(m);
        model::register(m);
        documents::register(m);
        extensions::register(m);
        registers::register(m);
        closing::register(m);
        rules::register(m);
        reports::register(m);
        review::register(m);
        usecases::register(m);
        regforms::register(m);
        ports::register(m);
        sections::register(m);
        setup::register(m);
    }
}
