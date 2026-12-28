//! The change of the method of valuing the issues from a method that names the receipts (ФІФО, the
//! identified cost) to the average cost, which names the items only. What a receipt left in the
//! stock is sold under its item since, so the money for it goes there too: it covers first the
//! goods that the receipt sold by the former method, and the rest is divided among the items by the
//! cost of what the receipt left on the day of the change
//! ([`crate::domain::goods_expense::paid_for_left`]). A rule of the program: the law names none.

use std::collections::{BTreeMap, HashMap};

use module_sdk_ledger::info::ACCOUNTING_POLICY;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::{method_of, valued_registers};
use module_sdk_ledger::typed::Ref;

use super::goods_cost::CostRow;
use super::goods_movements::{Fate, Goods, Lot, recorders_of_item};
use crate::domain::goods_expense::paid_for_left;
use crate::registers::goods_cost::{GoodsCostKind, GoodsCostRecord};

/// The changes of the method in the editions of the accounting policy.
pub struct MethodChanges<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    org: &'a Id,
    /// The first days of the editions.
    editions: Vec<Date>,
    sales: HashMap<Id, Vec<Sale>>,
    /// By the item and the day of the change.
    stock: HashMap<(Id, Date), Stock>,
}

/// An item on the day the method changed.
struct Stock {
    /// The cost that every receipt left.
    left: BTreeMap<Id, Amount>,
    /// The first movement of the item since that day.
    next: Option<Moment>,
}

/// The payments that moved to the item, as the register holds them: they go when the change of the
/// method is taken back.
pub fn has_moved(ctx: &ReadCtx<'_>, org: &Id, item: Ref<Item>) -> Result<bool> {
    let f = GoodsCostRecord::F;
    let of_item = DimFilter::new()
        .dim(f.kind, &GoodsCostKind::Moved)
        .eq(f.item.name(), item.id());
    let q = MovementQuery::new(GoodsCostRecord::CODE, *org).filter(of_item);
    Ok(!ctx.movements(&q)?.is_empty())
}

/// The cost of goods of a batch sold or used; brought back by the buyer: negative.
#[derive(Clone, Copy)]
struct Sale {
    moment: Moment,
    batch: Id,
    cost: Amount,
}

/// The goods of one item that a receipt brought.
struct Part {
    item: Id,
    /// The day the method changed; none: the issues still name the receipt.
    moved_on: Option<Date>,
    /// The first movement of the item since that day: the payment goes to the item with it, so a
    /// row never stands where nothing of the books does.
    moves_from: Option<Moment>,
    /// The cost left in the stock on that day.
    left: Amount,
    /// The payment for them that the item has already.
    moved: Amount,
}

/// What happened to a receipt since the change.
enum Event<'r> {
    Paid(&'r CostRow),
    /// Goods of the part, sold before the change, came back from the buyer.
    Back(usize, Amount),
}

impl<'a, 'c> MethodChanges<'a, 'c> {
    pub fn of(ctx: &'a ReadCtx<'c>, org: &'a Id) -> Result<Self> {
        let mut editions: Vec<Date> = ctx
            .info_history(ACCOUNTING_POLICY, Some(org), &[])?
            .iter()
            .map(|r| r.period)
            .collect();
        editions.sort_unstable();
        Ok(MethodChanges {
            ctx,
            org,
            editions,
            sales: HashMap::new(),
            stock: HashMap::new(),
        })
    }

    /// The first day after `since` on which the issues of the item name no receipt.
    fn averaged_after(&self, item: Id, since: Date) -> Result<Option<Date>> {
        for day in self.editions.iter().filter(|day| **day > since) {
            if self.average(item, *day)? {
                return Ok(Some(*day));
            }
        }
        Ok(None)
    }

    fn average(&self, item: Id, day: Date) -> Result<bool> {
        Ok(method_of(self.ctx, self.org, Ref::new(item), day)? == InventoryMethod::Average)
    }

    /// The first days of the editions of the month.
    pub fn days_in(&self, month: Period) -> Vec<Date> {
        let of_month = |day: &&Date| Period::of(**day) == month;
        self.editions.iter().filter(of_month).copied().collect()
    }

    /// Whether the edition of the policy of that day changed the method of the item to the average
    /// cost.
    pub fn averaged_on(&self, item: Id, day: Date) -> Result<bool> {
        Ok(self.editions.contains(&day)
            && self.average(item, day)?
            && !self.average(item, dates::prev_day(day))?)
    }

    /// Whether the method of the item was ever changed to the average cost.
    pub fn ever_averaged(&self, item: Id) -> Result<bool> {
        for day in &self.editions {
            if self.averaged_on(item, *day)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The payments that go from the receipts to the items: `paid` — the payments for goods in time
    /// order.
    pub fn moved(&mut self, goods: &mut Goods<'_, '_>, paid: &[CostRow]) -> Result<Vec<CostRow>> {
        let mut batches: BTreeMap<Id, Vec<&CostRow>> = BTreeMap::new();
        for row in paid.iter().filter(|r| r.kind == GoodsCostKind::Paid) {
            if let Some(batch) = row.lot.batch {
                batches.entry(batch).or_default().push(row);
            }
        }
        let mut out = Vec::new();
        for (batch, rows) in batches {
            out.extend(self.of_batch(goods, batch, &rows)?);
        }
        Ok(out)
    }

    fn of_batch(
        &mut self,
        goods: &mut Goods<'_, '_>,
        batch: Id,
        paid: &[&CostRow],
    ) -> Result<Vec<CostRow>> {
        let received_on = self.ctx.document(&batch)?.date;
        let mut parts = Vec::new();
        for (lot, _) in goods.received(&batch)? {
            parts.push(Part {
                item: lot.item,
                moved_on: self.averaged_after(lot.item, received_on)?,
                moves_from: None,
                left: Amount::ZERO,
                moved: Amount::ZERO,
            });
        }
        // The money is divided once for the whole receipt: a part whose issues still name it is
        // counted by the first change.
        let Some(first) = parts.iter().filter_map(|p| p.moved_on).min() else {
            return Ok(Vec::new());
        };

        let mut sold = Amount::ZERO;
        let mut events: Vec<(Moment, Event<'_>)> = Vec::new();
        events.extend(paid.iter().map(|row| (row.moment, Event::Paid(row))));
        for (i, part) in parts.iter_mut().enumerate() {
            let day = match part.moved_on {
                Some(day) => day,
                None => first,
            };
            let stock = self.stock(goods, part.item, day)?;
            if let Some(left) = stock.left.get(&batch) {
                part.left = left.max_of(Amount::ZERO);
            }
            part.moves_from = stock.next.filter(|_| part.moved_on.is_some());
            for sale in self.sales_of(goods, part.item)? {
                if sale.batch != batch {
                    continue;
                }
                if sale.moment.date < day {
                    sold += sale.cost;
                } else if part.moved_on.is_some() && sale.cost.is_negative() {
                    events.push((sale.moment, Event::Back(i, -sale.cost)));
                }
            }
        }
        events.sort_by_key(|(moment, _)| *moment);
        Ok(follow(&events, sold, &mut parts))
    }

    /// What the item had in the stock before the day.
    fn stock(&mut self, goods: &mut Goods<'_, '_>, item: Id, day: Date) -> Result<&Stock> {
        if !self.stock.contains_key(&(item, day)) {
            let read = self.read_stock(goods, item, day)?;
            self.stock.insert((item, day), read);
        }
        Ok(&self.stock[&(item, day)])
    }

    fn read_stock(&self, goods: &mut Goods<'_, '_>, item: Id, day: Date) -> Result<Stock> {
        let mut next: Option<Moment> = None;
        let mut by_batch: BTreeMap<Id, Amount> = BTreeMap::new();
        for register in valued_registers(self.ctx.app()) {
            let q = MovementQuery::new(register.register, *self.org)
                .filter(DimFilter::new().eq(register.item, item.to_string()));
            for m in self.ctx.movements(&q)? {
                if m.moment.date >= day {
                    next = match next {
                        Some(known) => Some(known.min(m.moment)),
                        None => Some(m.moment),
                    };
                    continue;
                }
                let of = module_sdk_ledger::stored_id(m.row.dim(register.batch), "вимір «Партія»")?;
                let amount = m.row.amount(register.amount)?;
                if let Some(of) = of {
                    *by_batch.entry(of).or_default() += if m.sign < 0 { -amount } else { amount };
                }
            }
        }
        let mut left: BTreeMap<Id, Amount> = BTreeMap::new();
        for (of, amount) in by_batch {
            // Goods that a buyer returned are of the receipt of their sale.
            let own = Lot {
                batch: Some(of),
                item,
            };
            for (lot, cost) in goods.lots(own, amount)? {
                if let Some(batch) = lot.batch {
                    *left.entry(batch).or_default() += cost;
                }
            }
        }
        Ok(Stock { left, next })
    }

    fn sales_of(&mut self, goods: &mut Goods<'_, '_>, item: Id) -> Result<Vec<Sale>> {
        if let Some(known) = self.sales.get(&item) {
            return Ok(known.clone());
        }
        let mut out = Vec::new();
        for recorder in recorders_of_item(self.ctx, self.org, Ref::new(item), None, None)? {
            let mut add = |moment: Moment, lot: Lot, cost: Amount| {
                if let Some(batch) = lot.batch.filter(|_| lot.item == item) {
                    out.push(Sale {
                        moment,
                        batch,
                        cost,
                    });
                }
            };
            for issue in goods.issued(&recorder)? {
                if matches!(issue.fate, Fate::Sold | Fate::Used) {
                    add(issue.at.moment, issue.lot, issue.cost);
                }
            }
            for back in goods.brought_back(&recorder)? {
                for (lot, cost) in back.lots {
                    add(back.at.moment, lot, -cost);
                }
            }
        }
        self.sales.insert(item, out.clone());
        Ok(out)
    }
}

/// The rows by the events in time order: every one moves what the items are to have by then.
fn follow(events: &[(Moment, Event<'_>)], sold: Amount, parts: &mut [Part]) -> Vec<CostRow> {
    let mut sold = sold;
    let mut paid = Amount::ZERO;
    let mut last: Option<&CostRow> = None;
    let mut out = Vec::new();
    for (moment, event) in events {
        match event {
            Event::Paid(row) => {
                paid += row.amount;
                last = Some(*row);
            }
            Event::Back(part, cost) => {
                sold -= *cost;
                parts[*part].left += *cost;
            }
        }
        // Without a payment there is nothing to move.
        if let Some(row) = last {
            let left: Vec<Amount> = parts.iter().map(|p| p.left).collect();
            for (part, due) in parts.iter_mut().zip(paid_for_left(paid, sold, &left)) {
                out.extend(part.give(due, *moment, row));
            }
        }
    }
    out
}

impl Part {
    /// The rows that bring the payment the item has to `due`: out of the receipt, into the item.
    /// They follow the payment `of`, on the day the item moves.
    fn give(&mut self, due: Amount, moment: Moment, of: &CostRow) -> Vec<CostRow> {
        let Some(from) = self.moves_from else {
            return Vec::new();
        };
        let more = due - self.moved;
        self.moved = due;
        let row = |batch: Option<Id>, amount: Amount| CostRow {
            moment: moment.max(from),
            lot: Lot {
                batch,
                item: self.item,
            },
            kind: GoodsCostKind::Moved,
            amount,
            ..of.clone()
        };
        vec![row(of.lot.batch, -more), row(None, more)]
    }
}
