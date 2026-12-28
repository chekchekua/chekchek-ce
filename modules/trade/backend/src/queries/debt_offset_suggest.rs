//! The mutual debts with a counterparty and the largest possible offset, the read model of
//! `trade.debtOffset.calculate` (the filling of a `trade.debt_offset`). The debts are in the
//! currency of their contracts, and only the debts in one currency are set off (ЦКУ ст. 601: the
//! claims are of the same kind).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use module_sdk_ledger::settlements::balance::{BalanceParams, settlements_balance};

/// A contract with a debt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "TradeContractDebt")]
pub struct ContractDebt {
    pub contract: Id,
    #[serde(rename = "contract$")]
    pub contract_name: String,
    /// In the currency of the contract.
    pub debt: Amount,
    pub currency: String,
}

/// Suggested filling of a debt offset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "TradeSuggestedOffset")]
pub struct OffsetSuggestion {
    pub customer_contract: Id,
    pub supplier_contract: Id,
    /// In the currency of both contracts.
    pub amount: Amount,
    pub currency: String,
}

/// Result of `trade.debtOffset.calculate`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "TradeDebtOffsetSuggestion")]
pub struct SuggestResult {
    /// Contracts where the counterparty owes us (largest debt first).
    pub customer: Vec<ContractDebt>,
    /// Contracts where we owe the counterparty (largest debt first).
    pub supplier: Vec<ContractDebt>,
    /// The largest possible offset, `null` when there is nothing to offset.
    pub suggestion: Option<OffsetSuggestion>,
}

/// A debt with its value in hryvnias: the debts of different currencies are compared by it.
struct Valued {
    row: ContractDebt,
    uah: Amount,
}

/// The largest offset of two debts in one currency: of all the pairs, the one worth the most in
/// hryvnias.
fn largest_offset(customer: &[Valued], supplier: &[Valued]) -> Option<OffsetSuggestion> {
    let mut best: Option<(Amount, OffsetSuggestion)> = None;
    for c in customer {
        for s in supplier.iter().filter(|s| s.row.currency == c.row.currency) {
            let worth = c.uah.min_of(s.uah);
            if best.as_ref().is_none_or(|(b, _)| worth > *b) {
                let suggestion = OffsetSuggestion {
                    customer_contract: c.row.contract,
                    supplier_contract: s.row.contract,
                    amount: c.row.debt.min_of(s.row.debt),
                    currency: c.row.currency.clone(),
                };
                best = Some((worth, suggestion));
            }
        }
    }
    best.map(|(_, s)| s)
}

/// Mutual debts with a counterparty and the largest possible offset.
pub fn debt_offset_suggest(
    ctx: &ReadCtx<'_>,
    org: Id,
    counterparty: Ref<Counterparty>,
    date: Option<Date>,
) -> Result<SuggestResult> {
    ctx.catalog_item_of("counterparty", &counterparty.id())?;
    let balances = settlements_balance(
        ctx,
        BalanceParams {
            org,
            date,
            counterparty: Some(counterparty.id()),
            contract: None,
            side: None,
        },
    )?;
    let mut customer = Vec::new();
    let mut supplier = Vec::new();
    for item in balances.items {
        let Some(contract) = item.contract else {
            continue;
        };
        if !item.debt.is_positive() {
            continue;
        }
        let debt = item.cur_amount.amount();
        if !debt.is_positive() {
            continue;
        }
        let row = Valued {
            row: ContractDebt {
                contract,
                contract_name: item.contract_name,
                debt,
                currency: item.cur_amount.currency().to_string(),
            },
            uah: item.debt,
        };
        if item.side == "SUPPLIER" {
            supplier.push(row);
        } else {
            customer.push(row);
        }
    }
    customer.sort_by_key(|c: &Valued| std::cmp::Reverse(c.uah));
    supplier.sort_by_key(|c: &Valued| std::cmp::Reverse(c.uah));
    let suggestion = largest_offset(&customer, &supplier);
    let rows = |side: Vec<Valued>| side.into_iter().map(|v| v.row).collect();
    Ok(SuggestResult {
        customer: rows(customer),
        supplier: rows(supplier),
        suggestion,
    })
}
