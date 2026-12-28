//! The closing module's JSON-RPC methods (`closing.*`) as use cases: the profit tax, the tax
//! losses, the tax on withdrawn capital and the declaration. The orchestrator methods
//! (`closing.month.list`, `closing.month.preview`, `closing.month.close`, `closing.month.reopen`,
//! `closing.year.close`, `closing.impact.start`) belong to the core closing
//! (`module_sdk_ledger::closing::usecases`).

mod bank_count_fill;
mod capital_withdrawal_fill;
mod capital_withdrawal_kind_list;
mod capital_withdrawal_tax_get;
mod count_protocol_fill;
mod declaration_get;
mod doubtful_debt_assessment_fill;
mod other_differences_get;
mod other_differences_set;
mod prior_year_income_set;
mod regime_get;
mod settlement_count_fill;
mod tax_loss_get;
mod tax_loss_set;

pub use bank_count_fill::BankCountFill;
pub use capital_withdrawal_fill::CapitalWithdrawalFill;
pub use capital_withdrawal_kind_list::CapitalWithdrawalKindList;
pub use capital_withdrawal_tax_get::CapitalWithdrawalTaxGet;
pub use count_protocol_fill::CountProtocolFill;
pub use declaration_get::{ProfitTaxDeclarationGet, ProfitTaxDeclarationInput};
pub use doubtful_debt_assessment_fill::DoubtfulDebtAssessmentFill;
pub use other_differences_get::OtherDifferencesGet;
pub use other_differences_set::{OtherDifferencesSet, SetOtherDifferencesInput};
pub use prior_year_income_set::{PriorYearIncomeSet, SetPriorYearIncomeInput};
pub use regime_get::ProfitTaxRegimeGet;
pub use settlement_count_fill::SettlementCountFill;
pub use tax_loss_get::TaxLossGet;
pub use tax_loss_set::{SetTaxLossInput, TaxLossSet};

/// `{org, year}` of the year methods and the year range 2000–2100 (shared with the core).
pub use module_sdk_ledger::closing::usecases::{OrgYearInput, check_year};

use module_sdk_ledger::prelude::*;

/// 1004 unless `org` is an organization.
pub(crate) fn require_org(ctx: &ReadCtx<'_>, org: &Id) -> Result<()> {
    if ctx
        .catalog_item_opt(org)?
        .is_none_or(|i| i.catalog_type != "organization")
    {
        return Err(Error::not_found(
            "organization",
            org,
            "Організацію не знайдено",
        ));
    }
    Ok(())
}

pub fn register(m: &mut ModuleBuilder<'_>) {
    m.usecase(TaxLossGet)
        .usecase(TaxLossSet)
        .usecase(OtherDifferencesGet)
        .usecase(OtherDifferencesSet)
        .usecase(ProfitTaxDeclarationGet)
        .usecase(ProfitTaxRegimeGet)
        .usecase(PriorYearIncomeSet)
        .usecase(CapitalWithdrawalTaxGet)
        .usecase(CapitalWithdrawalKindList)
        .usecase(DoubtfulDebtAssessmentFill)
        .usecase(CapitalWithdrawalFill)
        .usecase(BankCountFill)
        .usecase(SettlementCountFill)
        .usecase(CountProtocolFill);
}
