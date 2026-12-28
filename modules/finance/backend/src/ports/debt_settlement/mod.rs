//! The provider of the port `module_sdk_ledger::ports::DebtSettlement`: the payments under
//! financial contracts that the cash module's money documents post through it, and the current part
//! of long-term liabilities for closing step 92 ([`current_portions`]).
//!
//! A repayment first accrues interest up to the payment date, then covers the interest, and only
//! the remainder covers the principal (ЦКУ ст. 534: витрати → проценти → основна сума). The
//! principal is taken from the overdue part (605/606) first, then from the current part of a
//! long-term liability (611/612), then from the contract's account. A payment on a currency
//! liability books the exchange difference of the settled part on the payment date (НП(С)БО 21
//! п. 7–8) to the accounts given by the core's shared rule (`engine::fx::difference_targets`): 744
//! / 974 for investing and financing items, 714 / 945 for operating ones (Інструкція № 291,
//! рах. 71, 74, 94, 97).

mod current_portions;
mod natures;
mod settler;

use chrono::NaiveDate;
use module_sdk_ledger::core_catalogs::CashFlowActivity;
use module_sdk_ledger::ports::{
    ContractMoney, CurrentPortion, DebtSettlement, Settlement, SettlementRequest,
};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::acts_on;
use module_sdk_ledger::typed::TypedRow;

use crate::extensions::contract::ContractTerms;
use crate::model::at::At;
use crate::model::changed_rules::LEASE_INCOME_ONCE;
use crate::model::contract::{self, FinContract};
use crate::model::fin_kind::FinKind;
use crate::queries::lessor_books::LessorBooks;
use crate::queries::lessor_month;

/// The contract field of a money document; the port's errors are bound to it.
const CONTRACT: &str = <module_sdk_ledger::kinds::Contract as module_sdk_ledger::typed::Kind>::CODE;

/// The finance module's implementation of the engine service.
pub struct FinanceService;

/// An operation of a money document the module settles: the closed list of the port
/// ([`module_sdk_ledger::ports::FinanceOperation`]), the direction included.
pub(crate) use module_sdk_ledger::ports::FinanceOperation as FinanceOp;

/// Loan operations also work with an ordinary contract (without financial terms), as ordinary
/// operations; the other operations need a financial contract.
fn ordinary_allowed(op: FinanceOp) -> bool {
    matches!(op, FinanceOp::Loan | FinanceOp::LoanRepayment)
}

/// The contract kinds the operation accepts.
fn accepts(op: FinanceOp) -> &'static [FinKind] {
    use FinKind::*;
    match op {
        FinanceOp::Loan | FinanceOp::LoanRepayment => &[LoanReceived, AidReceived],
        FinanceOp::LoanFee => &[LoanReceived],
        FinanceOp::LoanIssue | FinanceOp::LoanCollection => &[LoanIssued, AidIssued],
        FinanceOp::InterestReceived => &[Deposit, LoanIssued],
        FinanceOp::LeasePayment => &[LeaseInFinance, LeaseInOperating],
        FinanceOp::LeaseReceipt => &[LeaseOutOperating],
        FinanceOp::DepositPlacement | FinanceOp::DepositReturn => &[Deposit],
    }
}

/// «для погашення отриманого кредиту оберіть договір кредиту (позики) отриманого».
fn wanted(op: FinanceOp) -> &'static str {
    match op {
        FinanceOp::Loan => {
            "для отримання кредиту оберіть договір кредиту (позики) або поворотної фінансової допомоги отриманої"
        }
        FinanceOp::LoanRepayment => {
            "для погашення отриманого кредиту оберіть договір кредиту (позики) отриманого або поворотної фінансової допомоги отриманої"
        }
        FinanceOp::LoanFee => "комісію сплачують за договором кредиту (позики) отриманого",
        FinanceOp::LoanIssue => {
            "для видачі позики оберіть договір позики виданої або поворотної фінансової допомоги виданої"
        }
        FinanceOp::LoanCollection => "для повернення виданої позики оберіть договір позики виданої",
        FinanceOp::InterestReceived => {
            "відсотки отримують за договором депозиту або позики виданої"
        }
        FinanceOp::LeasePayment => {
            "орендний платіж сплачують за договором оренди, де організація — орендар"
        }
        FinanceOp::LeaseReceipt => {
            "орендний платіж отримують за договором операційної оренди, де організація — орендодавець"
        }
        FinanceOp::DepositPlacement | FinanceOp::DepositReturn => {
            "оберіть договір депозиту (банківського вкладу)"
        }
    }
}

/// The operating lease of a lessor whose acts are the income of the rent on `date`.
fn lease_with_acts(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    contract: &Id,
    date: NaiveDate,
) -> Result<Option<FinContract>> {
    let Some(c) = contract::load(ctx, contract)?.filter(|c| c.kind == FinKind::LeaseOutOperating)
    else {
        return Ok(None);
    };
    Ok(acts_on(ctx, &c.org, &LEASE_INCOME_ONCE, date)?.then_some(c))
}

impl DebtSettlement for FinanceService {
    fn is_financial(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        contract: &Id,
    ) -> Result<bool> {
        Ok(contract::load(ctx, contract)?.is_some())
    }

    fn is_loan(&self, ctx: &dyn module_sdk_ledger::BoundedReads, contract: &Id) -> Result<bool> {
        Ok(contract::load(ctx, contract)?.is_some_and(|c| {
            matches!(
                c.kind,
                FinKind::LoanReceived
                    | FinKind::AidReceived
                    | FinKind::LoanIssued
                    | FinKind::AidIssued
            )
        }))
    }

    fn kind_activity(&self, contract: &CatalogItem) -> Result<Option<CashFlowActivity>> {
        if contract.catalog_type != CONTRACT {
            return Ok(None);
        }
        Ok(TypedRow::read(&contract.data, ContractTerms::F.fin_kind)?.map(FinKind::activity))
    }

    fn contract_money(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        contract: &Id,
        incoming: bool,
        date: NaiveDate,
    ) -> Result<ContractMoney> {
        let Some(c) = contract::load(ctx, contract)? else {
            return Ok(ContractMoney::Ordinary);
        };
        if incoming
            && lease_with_acts(ctx, contract, date)?.is_some()
            && LessorBooks::of(ctx, &c)?.first_act()?.is_some()
        {
            return Ok(ContractMoney::ByActs);
        }

        Ok(ContractMoney::Settled(
            FinanceOp::ALL
                .into_iter()
                .filter(|op| op.incoming() == incoming && accepts(*op).contains(&c.kind))
                .collect(),
        ))
    }

    fn settle(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        req: &SettlementRequest<'_>,
    ) -> Result<Option<Settlement>> {
        let c = contract::load(ctx, &req.contract)?;
        let op = req.operation;
        let Some(c) = c else {
            return match op {
                // Without financial terms, a loan stays an ordinary operation.
                None => Ok(None),
                Some(op) if ordinary_allowed(op) => Ok(None),
                Some(op) => Err(Error::field(
                    CONTRACT,
                    format!(
                        "Операція потребує договору з фінансовими умовами: {}",
                        wanted(op)
                    ),
                )),
            };
        };
        let Some(op) = op else {
            return Ok(None);
        };
        if !accepts(op).contains(&c.kind) {
            return Err(Error::field(
                CONTRACT,
                format!(
                    "Договір «{}» — {}; {}",
                    c.name,
                    c.kind.label_lower(),
                    wanted(op)
                ),
            ));
        }
        let currency = req.amount.currency();
        if c.currency() != currency || req.rate.currency() != currency {
            return Err(Error::field(
                CONTRACT,
                format!(
                    "Валюта договору «{}» ({}) не збігається з валютою рахунку ({})",
                    c.name,
                    c.currency(),
                    currency
                ),
            ));
        }
        let at = At::new(req.bound, Some(req.doc.id));
        let s = settler::Settler {
            ctx,
            c: &c,
            req,
            op,
            at,
            chart: ctx.chart()?,
        };
        s.run().map(Some)
    }

    fn lease_income_account(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        contract: &Id,
        date: NaiveDate,
    ) -> Result<Option<String>> {
        Ok(lease_with_acts(ctx, contract, date)?
            .map(|c| LessorBooks::income_account(&c).to_string()))
    }

    fn lease_act_refusal(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        contract: &Id,
        date: NaiveDate,
    ) -> Result<Option<String>> {
        match lease_with_acts(ctx, contract, date)? {
            Some(c) => lessor_month::act_refusal(ctx, &c, date),
            None => Ok(None),
        }
    }

    fn current_portions(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        date: NaiveDate,
    ) -> Result<Vec<CurrentPortion>> {
        current_portions::current_portions(ctx, org, date)
    }
}
