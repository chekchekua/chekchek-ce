//! The warehouse a new document of goods takes when the accountant has chosen none: the one the
//! card of the organization names for the side of the deal, or the only one there is. The order of
//! the list says nothing about where the goods lie, so among several warehouses the accountant
//! chooses. A module keeps other places in the catalog «Склади» too (the tank of a vehicle, coupons
//! at a supplier): it names them in the point [`SpecialPlaces`], and no document of goods takes such
//! a place unless the card names it.

use indexmap::IndexMap;
use kernel::Id;
use serde_json::Value;

use crate::accounting::catalogs::{OrganizationData, WarehouseData, WarehouseKind};
use crate::catalog::CatalogFilter;
use crate::error::Result;
use crate::kinds::Warehouse;
use crate::platform::app::{Many, Point};
use crate::posting::BoundedReads;
use crate::typed::{FieldName, Kind, Ref, TypedRow};

/// The extension point (`Many`) for the places that are records of «Склади» but not warehouses of
/// goods.
pub struct SpecialPlaces;

/// What [`SpecialPlaces`] takes: a field of the warehouse card and the values of it that mean such a
/// place.
pub struct SpecialPlace {
    pub field: FieldName,
    pub values: &'static [&'static str],
}

// surface: the point SpecialPlaces — the places that are records of «Склади» but not warehouses of
// goods (`Many`)
impl Point for SpecialPlaces {
    type Item = SpecialPlace;
    type Arity = Many;
    const NAME: &'static str = "special_places";
}

/// The side of the deal a document of goods is on. The goods of a return lie where the deal it
/// returns put them, so a return is on the side of that deal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarehouseSide {
    /// Goods bought: a receipt, a return to the supplier.
    Receipt,
    /// Goods sold: an invoice, a sale, a return from the customer.
    Sale,
}

/// The warehouse of a new document of goods on the `side` of the organization `org`: the one its
/// card names for the side, or the one it names for the other side, or the only ordinary warehouse.
/// `None` if the choice is the accountant's.
pub fn default_warehouse(
    ctx: &dyn BoundedReads,
    side: WarehouseSide,
    org: Option<Id>,
) -> Result<Option<Ref<Warehouse>>> {
    find(ctx, side, org, None)
}

/// [`default_warehouse`] among the warehouses of the `kind` alone, for a document that takes no
/// other (the goods of a store come from a wholesale warehouse). A warehouse of another kind that
/// the card names is passed over.
pub fn default_warehouse_of(
    ctx: &dyn BoundedReads,
    side: WarehouseSide,
    org: Option<Id>,
    kind: WarehouseKind,
) -> Result<Option<Ref<Warehouse>>> {
    find(ctx, side, org, Some(kind))
}

fn find(
    ctx: &dyn BoundedReads,
    side: WarehouseSide,
    org: Option<Id>,
    kind: Option<WarehouseKind>,
) -> Result<Option<Ref<Warehouse>>> {
    let of_kind = WarehouseData::F.kind;
    if let Some(org) = org
        && let Some(card) = ctx.catalog_item_opt(&org)?
    {
        let f = OrganizationData::F;
        let receipt = card.data.read(f.receipt_warehouse)?;
        let sale = card.data.read(f.sales_warehouse)?;
        let named = match side {
            WarehouseSide::Receipt => [receipt, sale],
            WarehouseSide::Sale => [sale, receipt],
        };
        for warehouse in named.into_iter().flatten() {
            let Some(card) = ctx.catalog_item_opt(&warehouse.id())? else {
                continue;
            };
            let fits = kind.is_none() || card.data.read(of_kind)? == kind;
            if fits && !card.deletion_mark {
                return Ok(Some(warehouse));
            }
        }
    }

    let filter = CatalogFilter {
        catalog_type: Warehouse::CODE.to_string(),
        is_group: Some(false),
        data_in: kind
            .map(|k| (of_kind.name().to_string(), vec![Value::from(k.code())]))
            .into_iter()
            .collect(),
        data_not_in: special_places(ctx),
        limit: Some(2),
        ..Default::default()
    };
    // The page of the bounded reads: two cards by a key, not the whole catalog.
    let (page, _) = ctx.catalog_page(&filter)?;
    Ok(match page.as_slice() {
        [only] => Some(Ref::new(only.id)),
        _ => None,
    })
}

/// The values of the card fields that mean a [`SpecialPlace`].
fn special_places(ctx: &dyn BoundedReads) -> IndexMap<String, Vec<Value>> {
    let mut special: IndexMap<String, Vec<Value>> = IndexMap::new();
    for place in ctx.app().contributions::<SpecialPlaces>() {
        let place = place.item();
        let values = place.values.iter().map(|v| Value::from(*v));
        special
            .entry(place.field.to_string())
            .or_default()
            .extend(values);
    }
    special
}
