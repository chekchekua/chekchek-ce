//! The port for the costs of рахунок 23 that name no cost object: whether the accounting policy
//! writes them off with the revenue of the month (НП(С)БО 16 «Витрати» п. 7) or keeps them in
//! progress until the accountant names the object (НП(С)БО 9 «Запаси» п. 6).
//!
//! The option belongs to mod-closing, whose step writes off the cost of services. In an organization
//! with cost accounting the steps of mod-production credit 23, and the same option holds there: they
//! ask for it through this port. Without a provider the costs are written off, the default of the
//! option.

use kernel::{Date, Id};

use crate::error::Result;
use crate::posting::PostingReads;

/// The choice of the accounting policy for the costs of 23 without a cost object.
#[engine_macros::scoped]
pub trait UnassignedCosts: Send + Sync {
    /// Whether the policy of `org` on `at` keeps them on 23.
    fn stay_in_progress(&self, ctx: &dyn PostingReads, org: &Id, at: Date) -> Result<bool>;
}
