//! The port of the income from services by the rows of the documents. A sale books a service on 703,
//! the rent on 713 and another service on 719 «Інші доходи від операційної діяльності» by the
//! account of its row. 713 and 719 have neither the item nor a cost object among their analytics, so
//! the ledger does not say which service the income is of; the documents do.
//!
//! The closing reads it before it says that the costs on 23 have no revenue recognized, and to match
//! those costs with their income (НП(С)БО 16 «Витрати» п. 7). The lessor's income reads which sales
//! under a lease are of other services ([`ServiceIncome::names_account`]).

use std::collections::BTreeSet;

use kernel::{Amount, Date, Id};

use super::CostObjectKey;
use crate::error::Result;
use crate::kinds::{Contract, Item};
use crate::posting::{BoundedReads, PostingReads};
use crate::typed::{Account, Ref};

/// The income of a service row of a posted document, or of a part of a split row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceIncomeRow {
    pub date: Date,
    pub document: Id,
    pub item: Ref<Item>,
    pub contract: Ref<Contract>,
    /// The cost object of the row, else of the header, else the service: the key of the same costs
    /// on 23.
    pub key: CostObjectKey,
    /// The account of the entries of the document. 704 means a decrease of the revenue of 703; the
    /// income on 713 and 719 falls on the same account. `None` means that the entries of the
    /// document are on several accounts and the account of the row is not recognized: the cards or
    /// the policy have changed since the posting.
    pub account: Option<Account>,
    /// Without VAT; a decrease of the price is negative.
    pub amount: Amount,
}

/// The income from services of the documents of a module.
#[engine_macros::scoped]
pub trait ServiceIncome: Send + Sync {
    /// What the rows of the posted sales of `org` through `to` with the income on 713 or 719 name:
    /// the services and the values of their analytics (the cost objects among them).
    fn on_other_income(&self, ctx: &dyn PostingReads, org: &Id, to: Date) -> Result<BTreeSet<Id>>;

    /// The service rows of the documents posted from `from` to `to`, in the order of the documents
    /// and their rows; with `only`, the rows of these keys. The rows of a document add up to its
    /// turnover on the accounts of income. The difference of a price in the equivalent of a foreign
    /// currency and the kopecks of the VAT of an advance are not the income of a service and are
    /// left out, as are manual entries.
    fn rows(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        from: Date,
        to: Date,
        only: Option<&BTreeSet<CostObjectKey>>,
    ) -> Result<Vec<ServiceIncomeRow>>;

    /// Whether a service row of the sale `document` (or of its adjustment) names `account` itself,
    /// so that the income there is the choice of the accountant and not of the contract. `false` for
    /// any other document.
    fn names_account(&self, ctx: &dyn BoundedReads, document: &Id, account: &str) -> Result<bool>;
}
