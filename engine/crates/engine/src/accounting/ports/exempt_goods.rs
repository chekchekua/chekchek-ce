//! The port of the goods used in exempt supplies that no costing request of the register `stock`
//! marks, for columns 6–9 of table 2 of Д4: «обсяги операцій з придбання товарів/послуг … які
//! використані в операціях, звільнених від оподаткування» (Порядок № 21, розд. V-1 п. 3) do not
//! depend on how the goods were supplied.
//!
//! A module whose exempt supplies leave no such request provides it
//! (`app.provide::<dyn ExemptGoods>(…)`), and the VAT module sums the contributions. The answers
//! come from the registers when the return is built, so they cover the documents posted by an
//! earlier version.

use kernel::{Date, Id, Qty};

use crate::accounting::kinds::Item;
use crate::accounting::stock::vat_parts::Taken;
use crate::error::Result;
use crate::posting::PostingReads;
use crate::typed::Ref;

/// The goods of an item that one document supplied exempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExemptGoodsUse {
    pub document: Id,
    pub day: Date,
    /// The goods by what they were bought as.
    pub goods: Taken,
}

/// The goods a module supplies exempt with no marked costing request of `stock`.
#[engine_macros::scoped]
pub trait ExemptGoods: Send + Sync {
    /// The items `org` supplied exempt on the days `from` to `to`.
    fn items(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        from: Date,
        to: Date,
    ) -> Result<Vec<Ref<Item>>>;

    /// The exempt supplies of `item` through `to`, without those whose benefit the law takes out of
    /// п. 198.5 ПКУ.
    fn uses(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        item: Ref<Item>,
        to: Date,
    ) -> Result<Vec<ExemptGoodsUse>>;

    /// The quantities of `item` that purchases of `org` through `to` brought to the module past the
    /// register `stock`, by document.
    fn bought(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        item: Ref<Item>,
        to: Date,
    ) -> Result<Vec<(Id, Qty)>>;
}
