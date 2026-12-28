//! The port of goods sets: an item that is sold by its parts. Its card lists the parts of one set;
//! the set itself is never in stock, and a sale of it writes the parts off at their cost
//! (НП(С)БО 9 п. 16) to the cost of the set: one item is sold, for one price.
//!
//! The list belongs to the stock module (`mod-inventory`), which provides the port; the sale and
//! the return of the trade module read it through [`parts_of`]. Without a provider no item is a
//! set.

use kernel::Qty;

use crate::catalog::CatalogItem;
use crate::core_catalogs::ItemData;
use crate::error::Result;
use crate::kinds::Item;
use crate::posting::BoundedReads;
use crate::typed::{Ref, TypedRow};
use crate::vat::VatRate;

/// A part of a goods set: how much of an item one set takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetPart {
    pub item: Ref<Item>,
    pub qty: Qty,
}

/// The goods sets of the enterprise.
#[engine_macros::scoped]
pub trait ItemSets: Send + Sync {
    /// The parts of one set of `item`; empty if the item is not sold by its parts.
    fn parts(&self, ctx: &dyn BoundedReads, item: Ref<Item>) -> Result<Vec<SetPart>>;
}

/// The parts of one set of `item`, through the port; empty if the item is not sold by its parts or
/// no module of the application keeps sets.
pub fn parts_of(ctx: &dyn BoundedReads, item: Ref<Item>) -> Result<Vec<SetPart>> {
    match ctx.port::<dyn ItemSets>() {
        Some(p) => p.parts(ctx, item),
        None => Ok(Vec::new()),
    }
}

/// The VAT of the supply of an item by its card: the rate and the ground of an exemption; `None`
/// without a rate on the card.
fn supply_vat(card: &CatalogItem) -> Result<Option<(VatRate, Option<String>)>> {
    let f = ItemData::F;
    match card.data.read(f.vat_rate)? {
        Some(rate) => Ok(Some((rate, card.data.read(f.vat_benefit_code)?))),
        None => Ok(None),
    }
}

/// Whether the cards of a set and of its part sell them under different VAT (another rate or
/// another ground of an exemption). A set is one line of a tax invoice at one rate, and an
/// exemption cannot be waived (ПКУ п. 30.4, 194.1). A card without a rate does not differ: a
/// material that is not sold on its own.
pub fn other_vat(set: &CatalogItem, part: &CatalogItem) -> Result<bool> {
    Ok(match (supply_vat(set)?, supply_vat(part)?) {
        (Some(set), Some(part)) => set != part,
        (Some(_) | None, None) | (None, Some(_)) => false,
    })
}

/// The first of `parts` sold under another VAT than `set` ([`other_vat`]).
pub fn part_of_other_vat(
    ctx: &dyn BoundedReads,
    set: Ref<Item>,
    parts: impl IntoIterator<Item = Ref<Item>>,
) -> Result<Option<Ref<Item>>> {
    let Some(set) = ctx.catalog_item_opt(&set.id())? else {
        return Ok(None);
    };
    for part in parts {
        if let Some(card) = ctx.catalog_item_opt(&part.id())?
            && other_vat(&set, &card)?
        {
            return Ok(Some(part));
        }
    }
    Ok(None)
}
