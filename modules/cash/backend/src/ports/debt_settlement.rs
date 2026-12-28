//! The money documents as a consumer of the finance module's [`DebtSettlement`] port: the provider
//! splits a payment under a contract with financial terms (interest first, ЦКУ ст. 534). Without a
//! provider, without a contract, or for a contract without financial terms, the module posts the
//! operation itself.

use crate::documents::money_common::shared::MoneyShared;
use module_sdk_ledger::cash::Holder;
use module_sdk_ledger::kernel;
use module_sdk_ledger::ports::DebtSettlement;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use crate::documents::common::preview_bound;
use crate::model::ops::{Op, OpNature};

/// Whether the contract of the document has financial terms (the finance module decides).
pub(crate) fn is_financial_contract(ctx: &dyn PostingReads, doc: &Document) -> Result<bool> {
    let Some(service) = ctx.port::<dyn DebtSettlement>() else {
        return Ok(false);
    };
    match doc.header.read(MoneyShared::F.contract)? {
        Some(contract) => service.is_financial(ctx, &contract.id()),
        None => Ok(false),
    }
}

/// The split of a payment under a financial contract by the finance module (the port
/// `module_sdk_ledger::ports::DebtSettlement`); `None` without the module, without a contract or
/// for a contract without financial terms.
pub(crate) fn finance_settlement(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    op: Op,
    amount: Amount,
    holder: &Holder,
    rate: Rate,
    at: Option<MomentBound>,
) -> Result<Option<module_sdk_ledger::ports::Settlement>> {
    let Some(service) = ctx.port::<dyn DebtSettlement>() else {
        return Ok(None);
    };
    let Some(contract) = doc.header.read(MoneyShared::F.contract)?.map(|r| r.id()) else {
        return Ok(None);
    };
    // An operation that depends on its corresponding account has neither its own nature nor
    // financial terms.
    let OpNature::Of(nature) = op.nature() else {
        return Ok(None);
    };
    // The amount in the holder's currency and the rate of that currency (the finance module's port
    // takes them typed).
    let currency = holder.currency_code().ok_or_else(|| {
        Error::validation(format!("Код валюти «{}» не за ISO 4217", holder.currency))
    })?;
    let rate = if currency.is_uah() {
        kernel::FxRate::uah()
    } else {
        kernel::FxRate::entered(currency, rate).map_err(|e| Error::validation(e.to_string()))?
    };
    let req = module_sdk_ledger::ports::SettlementRequest {
        doc,
        bound: at.unwrap_or_else(|| preview_bound(doc)),
        operation: op.finance_operation(),
        contract,
        amount: kernel::CurAmount::new(amount, currency),
        rate,
        nature,
    };
    service.settle(ctx, &req)
}
