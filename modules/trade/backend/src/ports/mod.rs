//! Ports of the core: [`retail_pricing`] adapts `module_sdk_ledger::stock::RetailPricing` (provider
//! `mod-retail`, optional in the manifest) to the trade documents; [`goods_papers`] contributes
//! `module_sdk_ledger::ports::GoodsPapers` (the primary documents of goods for the form of Порядок
//! № 496 of an entrepreneur); [`import_vat`] provides
//! `module_sdk_ledger::ports::ImportVat` (the VAT paid at customs) to the VAT module; [`lease_acts`]
//! reads `module_sdk_ledger::ports::DebtSettlement` (provider `mod-finance`, optional) for the acts
//! of the rent; [`service_income`] provides `module_sdk_ledger::ports::ServiceIncome` (the income
//! of the service rows) to the closing; [`vat_roles`]
//! contributes `module_sdk_ledger::ports::VatPostingRoles` (the compensating liabilities of an
//! assigned advance); [`debt_limitation`] provides `module_sdk_ledger::ports::DebtLimitation` (the
//! debts past the limitation period) to the count of the settlements.

pub mod assigned_advances;
mod debt_limitation;
pub mod goods_papers;
pub mod import_vat;
pub(crate) mod lease_acts;
pub mod retail_pricing;
pub mod service_income;
pub mod vat_roles;

/// Provides the module's ports.
pub fn register(m: &mut module_sdk_ledger::ModuleBuilder<'_>) {
    assigned_advances::register(m);
    debt_limitation::register(m);
    goods_papers::register(m);
    import_vat::register(m);
    service_income::register(m);
    vat_roles::register(m);
}
