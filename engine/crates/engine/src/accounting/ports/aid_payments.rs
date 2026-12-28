//! The port for the returnable financial aid an organization gives: a loan contract without
//! interest is «поворотна фінансова допомога» (пп. 14.1.257 ПКУ), and for a resident of Дія Сіті on
//! the special conditions it may be an object of the tax on withdrawn capital (пп. 135.2.1.7 ПКУ).
//!
//! mod-finance provides the port, mod-closing asks it. Without a provider there are no contracts of
//! aid.

use kernel::{Date, Id};

use crate::error::Result;
use crate::posting::{BoundedReads, PostingReads};

/// A payment that gives returnable financial aid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AidGiven {
    /// The money document.
    pub payment: Id,
    pub date: Date,
    /// The recipient.
    pub counterparty: Id,
    /// The contract of the aid.
    pub contract: Id,
    pub amount: kernel::Amount,
    /// What of this payment is not returned yet: a repayment settles the earliest payment of the
    /// contract first.
    pub left: kernel::Amount,
}

/// The returnable financial aid given.
#[engine_macros::scoped]
pub trait AidPayments: Send + Sync {
    /// The aid given by the payments of `org` dated `from..=to`, with what is not returned by the
    /// end of the day `on`.
    fn given(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        from: Date,
        to: Date,
        on: Date,
    ) -> Result<Vec<AidGiven>>;

    /// The aid that the money document `payment` gives, judged by its own entries; nothing is
    /// returned at that moment. `None` if it gives none.
    fn of_payment(&self, ctx: &dyn BoundedReads, payment: &Id) -> Result<Option<AidGiven>>;
}
