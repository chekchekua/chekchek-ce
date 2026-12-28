//! The main bank account (cash desk) of an organization in a currency: what a new document takes when
//! nothing names the account. One choice for the whole program, so the payment of wages and a bank
//! payment begin with the same account.
//!
//! In hryvnias it is the first account in the order of the codes. A foreign account is taken only when
//! no other fits: of two accounts in euros none is the main one, and the accountant chooses. Only a
//! current account can be the main one: an account in the VAT system receives only top-ups, a deposit
//! only the placements. An account that is not open on the date of the document is never taken.

use kernel::{Currency, Date, Id};

use super::catalogs::BankAccountKind;
use super::{Holder, HolderKind};
use crate::error::Result;
use crate::posting::BoundedReads;

/// The main holder of `org` on `date`, of the currency `currency` when it is given. `None` when no
/// holder fits: the accountant chooses.
///
/// The holders are read as a bounded page: the whole catalog of the organization or an error.
pub fn main_holder(
    ctx: &dyn BoundedReads,
    kind: HolderKind,
    org: &Id,
    date: Date,
    currency: Option<Currency>,
) -> Result<Option<Id>> {
    let mut items = ctx.catalog_items_page(kind.catalog(), Some(org))?;
    items.sort_by(|a, b| a.code.cmp(&b.code));
    let mut foreign = Vec::new();
    for item in &items {
        let holder = Holder::from_item(ctx, kind, item)?;
        let fits = currency.is_none_or(|c| holder.currency == c.to_string())
            && (kind == HolderKind::Cash || holder.bank_kind == BankAccountKind::Current.code())
            && holder.inactive_on(date).is_none();
        if !fits {
            continue;
        }
        if !holder.is_foreign() {
            return Ok(Some(holder.id));
        }
        foreign.push(holder.id);
    }
    Ok(match foreign.as_slice() {
        [only] => Some(*only),
        _ => None,
    })
}
