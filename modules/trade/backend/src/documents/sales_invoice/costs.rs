//! The costs a posted sale wrote off, read by its returns (the cost of the returned goods, with the
//! purchase costs entered after the sale, [`costs_for_return`]) and its adjustments (the minimum-base warning).
//!
//! A row whose item is a set sold by its parts has several costing requests, numbered as the parts
//! of the row ([`module_sdk_ledger::document::cost_columns::cost_line`]). A movement of another item
//! than the one of its row is therefore a part of a set: the composition of the day of the sale,
//! whatever the card of the set says now.

use std::collections::BTreeMap;

use module_sdk_ledger::document::cost_columns::row_of_line;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::late_costs::late_costs;
use module_sdk_ledger::stock::register::{STOCK, StockRecord};
use module_sdk_ledger::typed::{AnyDocRef, Ref};

use super::SalesInvoiceTables;

/// A set that a posted sale sold by its parts.
#[derive(Debug, Clone, PartialEq)]
pub struct SoldSet {
    pub item: Id,
    /// The sets sold, all rows together.
    pub qty: Qty,
    /// What the sale wrote off for them, by part.
    parts: BTreeMap<Id, Qty>,
}

impl SoldSet {
    /// The parts of `qty` sets: the share of what the sale wrote off.
    pub fn parts_of(&self, qty: Qty) -> Vec<(Id, Qty)> {
        self.parts
            .iter()
            .map(|(item, all)| {
                let share = if qty == self.qty {
                    *all
                } else {
                    Qty::new(all.decimal() * qty.decimal() / self.qty.decimal())
                };
                (*item, share)
            })
            .collect()
    }

    /// Whether the sale wrote `item` off as a part of the set.
    pub fn has_part(&self, item: Id) -> bool {
        self.parts.contains_key(&item)
    }
}

/// What a posted sale wrote off.
#[derive(Debug, Default)]
pub struct SaleCosts {
    /// The cost by item, a set at the cost of all its parts.
    pub items: BTreeMap<Id, (Qty, Amount)>,
    /// The sets sold by their parts.
    pub sets: Vec<SoldSet>,
}

impl SaleCosts {
    /// The set `item` that the sale sold by its parts.
    pub fn set(&self, item: Id) -> Option<&SoldSet> {
        self.sets
            .iter()
            .find(|s| s.item == item && s.qty.is_positive())
    }

    /// Adds the part `item` of the set in the row `row` of the sale.
    fn add_part(&mut self, set: Id, (item, qty): (Id, Qty), cost: Amount) {
        self.items.entry(set).or_insert((Qty::ZERO, Amount::ZERO)).1 += cost;
        let at = match self.sets.iter().position(|s| s.item == set) {
            Some(at) => at,
            None => {
                self.sets.push(SoldSet {
                    item: set,
                    qty: Qty::ZERO,
                    parts: BTreeMap::new(),
                });
                self.sets.len() - 1
            }
        };
        if let Some(sold) = self.sets.get_mut(at) {
            *sold.parts.entry(item).or_insert(Qty::ZERO) += qty;
        }
    }
}

/// The costs of the goods a sale wrote off: the derived (calculator) `stock` expenses per item, that
/// is, the movements of the sale as a recorder (a bounded read: the rows of one recorder).
pub fn sale_costs(ctx: &dyn module_sdk_ledger::BoundedReads, sale: &Document) -> Result<SaleCosts> {
    let f = StockRecord::F;
    let rows = sale.table_draft(SalesInvoiceTables::F.goods).strict()?;
    let mut out = SaleCosts::default();
    for m in ctx.recorder_movements(&sale.id)? {
        if m.register != STOCK || m.source == "primary" || m.sign >= 0 {
            continue;
        }
        let Some(item) = m.row.ref_id(f.item)? else {
            continue;
        };
        let (qty, cost) = (m.row.qty(f.qty.name())?, m.row.amount(f.amount.name())?);
        let e = out.items.entry(item).or_insert((Qty::ZERO, Amount::ZERO));
        e.0 += qty;
        e.1 += cost;
        let sold = row_of_line(rows.len(), m.line_no)
            .and_then(|i| rows.get(i))
            .and_then(|row| row.item)
            .map(|sold| sold.id());
        if let Some(set) = sold.filter(|sold| *sold != item) {
            out.add_part(set, (item, qty), cost);
        }
    }
    // The sets of a sale: its rows with their item.
    for set in &mut out.sets {
        for row in &rows {
            if let (Some(item), Some(qty)) = (row.item, row.line.qty)
                && item.id() == set.item
            {
                set.qty += qty;
            }
        }
        if let Some(e) = out.items.get_mut(&set.item) {
            e.0 += set.qty;
        }
    }
    Ok(out)
}

/// The costs of a sale from which a customer return at `before` takes its share: what the sale wrote
/// off ([`sale_costs`]) and the purchase costs of the sold goods entered since
/// ([`module_sdk_ledger::stock::late_costs`]).
pub fn costs_for_return(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    sale: &Document,
    before: Moment,
) -> Result<SaleCosts> {
    let mut out = sale_costs(ctx, sale)?;
    let mut late = BTreeMap::new();
    for (item, (qty, _)) in &out.items {
        let cost = late_costs(ctx, AnyDocRef(sale.id), Ref::new(*item), before)?;
        if qty.is_positive() && !cost.is_zero() {
            late.insert(*item, (*qty, cost));
        }
    }
    // A set takes the share of its parts.
    for set in &out.sets {
        let of_parts: Amount = set
            .parts
            .iter()
            .filter_map(|(part, qty)| late.get(part).map(|(all, cost)| qty.share_of(*all, *cost)))
            .sum();
        if let Some(e) = out.items.get_mut(&set.item) {
            e.1 += of_parts;
        }
    }
    for (item, (_, cost)) in late {
        if let Some(e) = out.items.get_mut(&item) {
            e.1 += cost;
        }
    }
    Ok(out)
}
