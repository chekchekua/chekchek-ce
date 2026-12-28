//! The balances of the settlements of one side by contract at the end of a day: a management view
//! beside the invoices for payment, which are not figures of the books.

use std::collections::HashMap;

use module_sdk_ledger::fx::contract_currency_strict;
use module_sdk_ledger::kernel::Currency;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{SettlementRecord, Side};
use module_sdk_ledger::typed::{Ref, RegisterRecord};

/// The currencies of the contracts read so far.
#[derive(Default)]
pub(crate) struct ContractCurrencies(HashMap<Id, Currency>);

impl ContractCurrencies {
    /// The currency of `contract` (UAH without one).
    pub(crate) fn of(&mut self, ctx: &ReadCtx<'_>, contract: Option<Id>) -> Result<Currency> {
        let Some(contract) = contract else {
            return Ok(Currency::UAH);
        };
        if let Some(currency) = self.0.get(&contract) {
            return Ok(*currency);
        }
        let currency = contract_currency_strict(ctx, Ref::new(contract))?;
        self.0.insert(contract, currency);
        Ok(currency)
    }

    fn is_foreign(&self, contract: Option<Id>) -> bool {
        contract
            .and_then(|c| self.0.get(&c))
            .is_some_and(|currency| !currency.is_uah())
    }
}

/// The balances of `side` by contract at the end of `on`, as in the register (positive for a debt,
/// negative for an advance), in the currency of the contract for the contracts in `currencies`.
pub(crate) fn contract_balances(
    ctx: &ReadCtx<'_>,
    org: &Id,
    on: Date,
    side: Side,
    currencies: &ContractCurrencies,
) -> Result<HashMap<Option<Id>, Amount>> {
    let rf = SettlementRecord::F;
    let known = ctx.currencies();
    let mut balances = HashMap::new();
    for r in ctx.balance(
        SettlementRecord::CODE,
        org,
        MomentBound::end_of_day(on),
        &DimFilter::new().dim(rf.side, &side),
        &[rf.side.name(), rf.counterparty.name(), rf.contract.name()],
    )? {
        let r = SettlementRecord::from_reg_row_in(&r, &known)?;
        let contract = r.contract.as_ref().map(Ref::id);
        let balance = if currencies.is_foreign(contract) {
            r.cur_amount.amount()
        } else {
            r.amount
        };
        *balances.entry(contract).or_insert(Amount::ZERO) += balance;
    }
    Ok(balances)
}
