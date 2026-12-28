//! The port of the ПДФО that a document of the payroll withheld, by the budget it is paid to
//! ([`IncomeTaxBudget`]): one accrual may hold wages, a benefit and a fee, and their tax goes to
//! different budget accounts. The payroll provides it; the tax payment of the money module
//! (`cash.bank_payment`) warns when the ПДФО of one kind of income is paid to the account of
//! another. The ПДФО withheld elsewhere (dividends, rent, interest) is told by its entry.

use kernel::{Amount, Id};

use crate::accounting::catalogs::IncomeTaxBudget;
use crate::error::Result;
use crate::typed::AnyDocRef;

/// The ПДФО withheld by the documents of the payroll.
#[engine_macros::scoped]
pub trait WithheldIncomeTax: Send + Sync {
    /// The ПДФО that the posted document `recorder` of `org` withheld, by budget; empty when it is
    /// not a document of the provider.
    fn by_budget(
        &self,
        ctx: &dyn crate::posting::PostingReads,
        org: &Id,
        recorder: AnyDocRef,
    ) -> Result<Vec<(IncomeTaxBudget, Amount)>>;
}
