//! The goods of the list on the wholesale warehouses: the balances on a day and the movements of a
//! month by document, from the register `stock`. The warehouses of the shops are outside the report
//! (Порядок, розд. III п. 8: the goods passed to the own shops leave the balance); only what a
//! supplier delivered right to a shop is read of them, from `stock` and from 282 «Товари в торгівлі».

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{WarehouseData, WarehouseKind};
use module_sdk_ledger::gl::EntryQuery;
use module_sdk_ledger::kernel::Period;
use module_sdk_ledger::kinds::{Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::{Kind, Ref, RegisterRecord, TypedRow};

use crate::extensions::item::{Kinds, Measure, measure};
use crate::extensions::warehouse::StoragePlace;

/// The goods a document moved, in the units of the item; what came in is positive.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Moved {
    pub in_warehouses: Qty,
    pub in_shops: Qty,
}

/// The listed goods each document moved.
pub type Movements = BTreeMap<Id, BTreeMap<Ref<Item>, Moved>>;

/// A warehouse, as the report needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub name: String,
    pub number: Option<String>,
    pub is_shop: bool,
}

/// The cards the report reads, each once.
pub struct Goods<'c> {
    pub ctx: &'c dyn PostingReads,
    pub org: Id,
    pub month: Period,
    pub kinds: Kinds,
    items: BTreeMap<Ref<Item>, (String, Measure)>,
    places: BTreeMap<Ref<Warehouse>, Place>,
}

/// The quantity of each of the goods on each warehouse.
pub type Balances = BTreeMap<(Ref<Warehouse>, Ref<Item>), Qty>;

impl<'c> Goods<'c> {
    pub fn of(ctx: &'c dyn PostingReads, org: Id, month: Period) -> Result<Goods<'c>> {
        Ok(Goods {
            ctx,
            org,
            month,
            kinds: Kinds::on(ctx, month.last_day())?,
            items: BTreeMap::new(),
            places: BTreeMap::new(),
        })
    }

    /// The name of an item and how the report takes it.
    pub fn item(&mut self, item: Ref<Item>) -> Result<(String, Measure)> {
        if let Some(known) = self.items.get(&item) {
            return Ok(known.clone());
        }
        let card = self.ctx.catalog_item_of(Item::CODE, &item.id())?;
        let read = (card.name.clone(), measure(&card, &self.kinds)?);
        self.items.insert(item, read.clone());
        Ok(read)
    }

    fn is_listed(&mut self, item: Ref<Item>) -> Result<bool> {
        Ok(self.item(item)?.1 != Measure::Outside)
    }

    pub fn place(&mut self, warehouse: Ref<Warehouse>) -> Result<Place> {
        if let Some(known) = self.places.get(&warehouse) {
            return Ok(known.clone());
        }
        let card = self.ctx.catalog_item_of(Warehouse::CODE, &warehouse.id())?;
        let place = Place {
            number: card
                .data_draft::<StoragePlace>()
                .strict()?
                .excise_place_number
                .filter(|n| !n.trim().is_empty()),
            is_shop: card.data.read(WarehouseData::F.kind)? == Some(WarehouseKind::Retail),
            name: card.name,
        };
        self.places.insert(warehouse, place.clone());
        Ok(place)
    }

    /// The listed goods on the wholesale warehouses at `at`.
    pub fn balances(&mut self, at: MomentBound) -> Result<Balances> {
        let s = StockRecord::F;
        let rows = self.ctx.balance(
            StockRecord::CODE,
            &self.org,
            at,
            &DimFilter::new(),
            &[s.warehouse.name(), s.item.name()],
        )?;
        let mut out = BTreeMap::new();
        for row in &rows {
            let qty = row.qty(s.qty.name())?;
            let (Some(warehouse), Some(item)) = (row.ref_id(s.warehouse)?, row.ref_id(s.item)?)
            else {
                continue;
            };
            let (warehouse, item) = (Ref::new(warehouse), Ref::new(item));
            if !qty.is_zero() && self.is_listed(item)? && !self.place(warehouse)?.is_shop {
                out.insert((warehouse, item), qty);
            }
        }
        Ok(out)
    }

    /// The listed goods each document of the month moved.
    pub fn movements(&mut self) -> Result<Movements> {
        let mut out = Movements::new();
        let query = MovementQuery::new(StockRecord::CODE, self.org)
            .after(MomentBound::start_of_day(self.month.first_day()))
            .through(MomentBound::end_of_day(self.month.last_day()));
        for m in self.ctx.movements(&query)? {
            let r = StockRecord::from_movement(&m)?;
            let (Some(warehouse), Some(item)) = (r.warehouse, r.item) else {
                continue;
            };
            if r.qty.is_zero() || !self.is_listed(item)? {
                continue;
            }
            let qty = if m.sign > 0 { r.qty } else { -r.qty };
            let of = out
                .entry(m.recorder_id)
                .or_default()
                .entry(item)
                .or_default();
            if self.place(warehouse)?.is_shop {
                of.in_shops += qty;
            } else {
                of.in_warehouses += qty;
            }
        }
        self.at_sale_prices(&mut out)?;
        self.only_deliveries_in_shops(&mut out)?;
        Ok(out)
    }

    /// The goods that came to the shops at sale prices, which are outside `stock`.
    fn at_sale_prices(&mut self, out: &mut Movements) -> Result<()> {
        let account = acc::GOODS_IN_RETAIL.code();
        let entries = self.ctx.gl_entries(&EntryQuery {
            org: Some(self.org),
            from: Some(self.month.first_day()),
            to: Some(self.month.last_day()),
            account: Some(account.into()),
            ..Default::default()
        })?;
        for e in &entries {
            let g = &e.entry;
            for (side, sub, qty) in [
                (&g.dr, &g.dr_sub, g.dr_qty),
                (&g.cr, &g.cr_sub, g.cr_qty.map(|q| -q)),
            ] {
                let (true, Some(qty)) = (side.starts_with(account), qty) else {
                    continue;
                };
                let Some(item) = sub[0].as_deref().map(Id::parse).transpose()? else {
                    continue;
                };
                let item = Ref::new(item);
                if self.is_listed(item)? {
                    let of = out
                        .entry(e.recorder_id)
                        .or_default()
                        .entry(item)
                        .or_default();
                    of.in_shops += qty;
                }
            }
        }
        Ok(())
    }

    /// Of the movements of the shops only those of a supplier's document matter: the rest is the
    /// trade of the shop.
    fn only_deliveries_in_shops(&self, out: &mut Movements) -> Result<()> {
        let app = self.ctx.app();
        for (document, items) in out.iter_mut() {
            let bought = match self.ctx.document_type_of(document)? {
                Some(ty) => {
                    app.document_has(&ty, Cap::Supply(Side::Supplier))
                        || app.document_has(&ty, Cap::SupplyReturn(Side::Supplier))
                }
                None => false,
            };
            for moved in items.values_mut() {
                if !bought {
                    moved.in_shops = Qty::ZERO;
                }
            }
            items.retain(|_, m| !m.in_warehouses.is_zero() || !m.in_shops.is_zero());
        }
        out.retain(|_, items| !items.is_empty());
        Ok(())
    }
}
