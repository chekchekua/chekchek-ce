//! The port of the limitation period of a debt (ЦКУ ст. 257): which part of a receivable or of a
//! payable is past it. The act of the count of the settlements names such debts (Положення про
//! інвентаризацію № 879, розд. III п. 7.3, 7.5). The module that keeps the terms of payment and the
//! acknowledgements of debts provides it; without a provider the commission enters the amounts.

use kernel::{Amount, Date, Id, MomentBound};

use crate::error::Result;
use crate::kinds::{Contract, Counterparty};
use crate::posting::BoundedReads;
use crate::typed::Ref;

/// The debt a question is about.
#[derive(Debug, Clone, Copy)]
pub struct DebtQuery<'a> {
    pub org: Id,
    pub account: &'a str,
    pub counterparty: Ref<Counterparty>,
    pub contract: Ref<Contract>,
    /// They owe the enterprise; otherwise the enterprise owes them.
    pub receivable: bool,
    /// The moment the debt is read at.
    pub at: MomentBound,
    /// The day the limitation period is judged on.
    pub on: Date,
}

/// The part of a debt whose limitation period has passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpiredDebt {
    pub amount: Amount,
    /// The day the oldest part of it was due.
    pub due: Date,
}

/// The limitation period of the debts of the counterparties.
#[engine_macros::scoped]
pub trait DebtLimitation: Send + Sync {
    /// The part of the debt past its limitation period; `None` when there is none, or when the
    /// provider does not keep the terms of the account.
    fn expired(&self, ctx: &dyn BoundedReads, debt: &DebtQuery<'_>) -> Result<Option<ExpiredDebt>>;
}
