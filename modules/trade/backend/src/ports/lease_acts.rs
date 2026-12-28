//! The acts of the rent, through the optional port `DebtSettlement` of the finance module: a sale of
//! services under a contract by which the organization lets its property under an operating lease is
//! its rent, other operating income (Інструкція № 291, рах. 713), recognized once. Without the module
//! there are no such contracts, and a service is revenue by its item.

use module_sdk_ledger::ports::DebtSettlement;
use module_sdk_ledger::prelude::*;

/// The income account of the services under `contract` on `date`, when they are the rent.
pub(crate) fn income_account(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    contract: &Id,
    date: chrono::NaiveDate,
) -> Result<Option<String>> {
    match ctx.port::<dyn DebtSettlement>() {
        Some(service) => service.lease_income_account(ctx, contract, date),
        None => Ok(None),
    }
}

/// Why the act may not be entered on `date`: the rent of the month was received as a lease payment.
pub(crate) fn refusal(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    contract: &Id,
    date: chrono::NaiveDate,
) -> Result<Option<String>> {
    match ctx.port::<dyn DebtSettlement>() {
        Some(service) => service.lease_act_refusal(ctx, contract, date),
        None => Ok(None),
    }
}
