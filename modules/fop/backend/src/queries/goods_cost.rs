//! What an entrepreneur on the general system paid for goods and what of them is sold or used, as
//! the rows of the register `fop.goods_cost`. The rows of a contract or of an item depend on its
//! own documents only, so a change replays them alone.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use module_sdk_ledger::core_docs::opening_contributor::OPENING_BALANCE;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{SettlementRecord, Side};
use module_sdk_ledger::stock::{valued_register, valued_registers};
use module_sdk_ledger::typed::{AnyDocRef, Ref, RegisterRecord};

use super::customer_deals::{BuyerDeal, BuyerKey, buyer_deals_of, general_on, sale_deal_of};
use super::goods_movements::{
    BroughtBack, Fate, Gone, Goods, Lot, Lots, Pool, add, recorders_of_item,
};
use super::method_change::MethodChanges;
use super::supplier_deals::{DealKey, SupplierDeal, deals_of};
use crate::domain::buyer_money::{SaleState, settle};
use crate::domain::goods_expense::Change;
use crate::domain::payment_matching::{
    Credited, Event, Lowered, Match, Purpose, Subject, Undone, share, split,
};
use crate::model::status::Timeline;
use crate::registers::goods_cost::{CostOrigin, GoodsCostKind, GoodsCostRecord};

/// A row of the register.
#[derive(Debug, Clone)]
pub struct CostRow {
    /// The movement the row follows: its document and line.
    pub at: StoredMovement,
    pub moment: Moment,
    pub lot: Lot,
    pub kind: GoodsCostKind,
    pub amount: Amount,
    pub contract: Option<Id>,
    /// The day of the payment to the supplier.
    pub paid_on: Option<Date>,
    /// The document of the payment to the supplier.
    pub paid_by: Option<Id>,
}

impl CostRow {
    pub fn movement(&self) -> RegMovement {
        GoodsCostRecord {
            batch: self.lot.batch.map(AnyDocRef),
            item: Ref::new(self.lot.item),
            kind: self.kind,
            contract: self.contract.map(Ref::new),
            amount: self.amount,
        }
        .receipt()
        .with(&CostOrigin {
            paid_on: self.paid_on,
            paid_by: self.paid_by,
        })
    }

    /// Reads a stored row.
    pub fn stored(m: StoredMovement) -> Result<Self> {
        let r = GoodsCostRecord::from_reg_row(&m.row)?;
        let origin = m.attr::<CostOrigin>()?;
        Ok(CostRow {
            moment: m.moment,
            lot: Lot {
                batch: r.batch.map(|b| b.id()),
                item: r.item.id(),
            },
            kind: r.kind,
            amount: if m.sign < 0 { -r.amount } else { r.amount },
            contract: r.contract.map(|c| c.id()),
            paid_on: origin.as_ref().and_then(|o| o.paid_on),
            paid_by: origin.and_then(|o| o.paid_by),
            at: m,
        })
    }

    /// The order in time: at one moment the payment moves to the item before the item is sold.
    pub fn order(&self) -> (Moment, bool) {
        (self.moment, self.kind != GoodsCostKind::Moved)
    }

    /// The change of the pool. `past`: whether a payment of that day is in the expenses of a past
    /// year whole.
    pub fn change(&self, past: impl Fn(Date) -> bool) -> Change {
        match self.kind {
            GoodsCostKind::Paid | GoodsCostKind::Moved => Change::Paid {
                amount: self.amount,
                past: self.paid_on.is_some_and(past),
            },
            GoodsCostKind::Used | GoodsCostKind::Cheaper => Change::Used(self.amount),
        }
    }
}

/// The debt for the goods of a receipt since it was last lowered, and what is paid of it.
struct GoodsDebt {
    whole: Amount,
    paid: Amount,
    lots: Lots,
}

impl GoodsDebt {
    /// Starts the count anew from what is not paid yet.
    fn rebase(&mut self) {
        for (_, cost) in &mut self.lots {
            *cost -= share(*cost, self.paid, self.whole);
        }
        self.whole -= self.paid;
        self.paid = Amount::ZERO;
    }

    /// The supplier returned `amount` of the money for the goods `lots`: they are owed for again.
    fn reopen(&mut self, amount: Amount, lots: &Lots) {
        self.rebase();
        self.whole += amount;
        for (lot, cost) in lots {
            add(&mut self.lots, *lot, *cost);
        }
    }

    /// The goods that the next `amount` of the debt pays for.
    fn pay(&mut self, amount: Amount) -> Lots {
        let from = self.paid;
        self.paid += amount;
        let of = |cost: Amount, paid: Amount| share(cost, paid, self.whole);
        self.lots
            .iter()
            .map(|(lot, cost)| (*lot, of(*cost, self.paid) - of(*cost, from)))
            .collect()
    }

    /// The debt is less by `amount` and the goods by `gone`. What was paid for the goods gone over
    /// their part is for the goods left: returns the change of what is paid for.
    fn lower(&mut self, amount: Amount, gone: &Lots) -> Lots {
        self.rebase();
        self.whole -= amount;
        for (lot, cost) in gone {
            if let Some((_, left)) = self.lots.iter_mut().find(|(l, _)| l == lot) {
                *left -= *cost;
            }
        }

        let (over, mut moved): (Amount, Lots) = self
            .lots
            .iter()
            .filter(|(_, left)| left.is_negative())
            .fold(
                (Amount::ZERO, Vec::new()),
                |(sum, mut moved), (lot, left)| {
                    moved.push((*lot, *left));
                    (sum - *left, moved)
                },
            );
        self.lots.retain(|(_, left)| left.is_positive());
        let left: Vec<Amount> = self.lots.iter().map(|(_, left)| *left).collect();
        let over = over.min_of(left.iter().copied().sum());
        for ((lot, left), part) in self.lots.iter_mut().zip(split(over, &left)) {
            *left -= part;
            moved.push((*lot, part));
        }
        moved
    }
}

/// What happened to the debts for goods at an event, in the order of the rows.
enum Debt<'a> {
    Lowered(&'a Lowered),
    Credited(&'a Credited),
    /// With the index of the match; none: paid by the money for returned goods.
    Paid(&'a Match, Option<usize>),
    Undone(&'a Undone),
}

/// The payments for the goods of the receipts of a contract.
struct PaidGoods<'a, 'g, 'c> {
    deal: &'a SupplierDeal,
    goods: &'a mut Goods<'g, 'c>,
    /// By the event of the receipt and its part.
    debts: HashMap<(usize, usize), GoodsDebt>,
    /// By the event that lowered the debt.
    gone: HashMap<usize, Vec<Gone>>,
    /// What every match paid for.
    paid: HashMap<usize, Lots>,
    rows: Vec<CostRow>,
}

impl PaidGoods<'_, '_, '_> {
    fn row(&mut self, at: usize, kind: GoodsCostKind, lots: Lots, payment: Option<usize>) {
        let at = &self.deal.steps[at].at;
        let payment = payment.map(|p| &self.deal.steps[p].at);
        self.rows
            .extend(lots.into_iter().map(|(lot, amount)| CostRow {
                at: at.clone(),
                moment: at.moment,
                lot,
                kind,
                amount,
                contract: Some(self.deal.key.contract.id()),
                paid_on: payment.map(|p| p.moment.date),
                paid_by: payment.map(|p| p.recorder_id),
            }));
    }

    fn debt(&mut self, receipt: usize, part: usize) -> Result<Option<&mut GoodsDebt>> {
        let Event::Receipt(parts) = &self.deal.events[receipt].1 else {
            return Ok(None);
        };
        Ok(Some(match self.debts.entry((receipt, part)) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(GoodsDebt {
                whole: parts[part].amount,
                paid: Amount::ZERO,
                lots: self
                    .goods
                    .received(&self.deal.steps[receipt].at.recorder_id)?,
            }),
        }))
    }

    fn apply(&mut self, at: usize, debt: &Debt<'_>) -> Result<()> {
        match debt {
            Debt::Lowered(l) => {
                let gone = self.part_gone(at, l.amount, l.whole);
                let moved = match self.debt(l.receipt, l.part)? {
                    Some(debt) => debt.lower(l.amount, &gone),
                    None => Vec::new(),
                };
                self.row(at, GoodsCostKind::Paid, moved, None);
            }
            Debt::Credited(c) => {
                let mut gone = self.part_gone(at, c.amount, c.whole);
                for (_, cost) in &mut gone {
                    *cost = -*cost;
                }
                self.row(at, GoodsCostKind::Paid, gone, None);
            }
            Debt::Paid(m, index) => {
                let lots = match self.debt(m.receipt, m.part)? {
                    Some(debt) => debt.pay(m.amount),
                    None => Vec::new(),
                };
                if let Some(index) = index {
                    self.paid.insert(*index, lots.clone());
                }
                self.paid_row(at, m, lots);
            }
            Debt::Undone(u) => {
                let m = &self.deal.matching.matches[u.of];
                let mut lots = match self.paid.get(&u.of) {
                    Some(lots) => lots.clone(),
                    None => Vec::new(),
                };
                for (_, cost) in &mut lots {
                    *cost = share(*cost, u.amount, m.amount);
                }
                if let Some(debt) = self.debt(m.receipt, m.part)? {
                    debt.reopen(u.amount, &lots);
                }
                for (_, cost) in &mut lots {
                    *cost = -*cost;
                }
                self.paid_row(at, m, lots);
            }
        }
        Ok(())
    }

    /// What the match paid for, but for an expense of its own date already (a payment for services)
    /// and for no expense at all.
    fn paid_row(&mut self, at: usize, m: &Match, lots: Lots) {
        let of_goods = match m.purpose {
            Some(Purpose::Upkeep) => false,
            Some(Purpose::Services) => !m.in_advance(),
            Some(Purpose::Goods | Purpose::Assets) | None => true,
        };
        if of_goods {
            self.row(at, GoodsCostKind::Paid, lots, Some(m.payment));
        }
    }

    /// The cost of the goods gone at the event `at` that falls on `amount` of its `whole`.
    fn part_gone(&self, at: usize, amount: Amount, whole: Amount) -> Lots {
        let mut out = Vec::new();
        for g in self.gone.get(&at).into_iter().flatten() {
            add(&mut out, g.lot, share(g.cost, amount, whole));
        }
        out
    }
}

/// The payments for goods under a contract with a supplier, less the goods returned and the price
/// cuts.
pub fn paid_rows(
    ctx: &ReadCtx<'_>,
    org: &Id,
    key: DealKey,
    goods: &mut Goods<'_, '_>,
) -> Result<Vec<CostRow>> {
    let deal = SupplierDeal::load(ctx, org, key, None)?;
    let mut book = PaidGoods {
        deal: &deal,
        goods,
        debts: HashMap::new(),
        gone: HashMap::new(),
        paid: HashMap::new(),
        rows: Vec::new(),
    };
    for (at, (_, event)) in deal.events.iter().enumerate() {
        if let Event::Lowered { receipt, .. } = event {
            let receipt = receipt.map(|r| AnyDocRef(deal.steps[r].at.recorder_id));
            let gone = book
                .goods
                .lowered(&deal.steps[at].at.recorder_id, receipt)?;
            let used = gone.iter().map(|g| (g.lot, -g.used)).collect();
            book.row(at, GoodsCostKind::Cheaper, used, None);
            book.gone.insert(at, gone);
        }
    }

    let m = &deal.matching;
    let mut debts: Vec<(usize, Debt<'_>)> = Vec::new();
    debts.extend(m.lowered.iter().map(|l| (l.at, Debt::Lowered(l))));
    debts.extend(m.credited.iter().map(|c| (c.at, Debt::Credited(c))));
    let matches = m.matches.iter().enumerate().map(|(i, m)| (m, Some(i)));
    debts.extend(
        matches
            .chain(m.covered.iter().map(|m| (m, None)))
            .filter(|(m, _)| m.subject == Subject::Goods)
            .map(|(m, index)| (m.payment.max(m.receipt), Debt::Paid(m, index))),
    );
    let undone = m.undone.iter();
    debts.extend(
        undone
            .filter(|u| m.matches[u.of].subject == Subject::Goods)
            .map(|u| (u.at, Debt::Undone(u))),
    );
    debts.sort_by_key(|(at, _)| *at);
    for (at, debt) in &debts {
        book.apply(*at, debt)?;
    }
    let rows = kept(book.rows);
    with_moved(ctx, org, goods, rows)
}

/// The payments with what of them goes to the items since the method of valuing changed.
fn with_moved(
    ctx: &ReadCtx<'_>,
    org: &Id,
    goods: &mut Goods<'_, '_>,
    mut paid: Vec<CostRow>,
) -> Result<Vec<CostRow>> {
    let moved = MethodChanges::of(ctx, org)?.moved(goods, &paid)?;
    paid.extend(moved);
    Ok(kept(paid))
}

/// The rows in time order, without the empty ones.
fn kept(mut rows: Vec<CostRow>) -> Vec<CostRow> {
    rows.retain(|r| !r.amount.is_zero());
    rows.sort_by_key(CostRow::order);
    rows
}

/// What happened to the sales of a contract with a buyer.
enum Fact {
    /// The settlements: the index of the event.
    Settled(usize),
    /// The cost of a sale: more of it, or less.
    Cost(usize, Lot, Amount),
}

/// The cost of the goods sold under a contract, as far as the buyer paid for them.
pub fn sold_rows(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    key: BuyerKey,
    goods: &mut Goods<'_, '_>,
) -> Result<Vec<CostRow>> {
    let deal = BuyerDeal::load(ctx, org, timeline, key, goods)?;
    let mut facts: Vec<(Moment, bool, StoredMovement, Fact)> = Vec::new();
    for (i, change) in deal.changes.iter().enumerate() {
        let at = &change.at;
        facts.push((at.moment, true, at.clone(), Fact::Settled(i)));
        if deal.sale(&at.recorder_id) == Some(i) && sale_deal_of(ctx, &at.recorder_id)? == Some(key)
        {
            for issue in goods.issued(&at.recorder_id)? {
                if issue.fate == Fate::Sold {
                    let on = StoredMovement {
                        line_no: at.line_no,
                        ..issue.at
                    };
                    facts.push((on.moment, false, on, Fact::Cost(i, issue.lot, issue.cost)));
                }
            }
        }
        for back in goods.brought_back(&at.recorder_id)? {
            let Some(sale) = back.sale.and_then(|s| deal.sale(&s)) else {
                continue;
            };
            for (lot, cost) in back.lots {
                facts.push((at.moment, false, at.clone(), Fact::Cost(sale, lot, -cost)));
            }
        }
    }
    facts.sort_by_key(|(moment, settled, _, _)| (*moment, *settled));
    Ok(kept(follow(&facts, &settle(&deal.events), key)))
}

/// Follows the sales: after every fact the cost used is the share the buyer paid.
fn follow(
    facts: &[(Moment, bool, StoredMovement, Fact)],
    settled: &[Vec<SaleState>],
    key: BuyerKey,
) -> Vec<CostRow> {
    let mut states: HashMap<usize, SaleState> = HashMap::new();
    let mut costs: BTreeMap<usize, BTreeMap<Lot, (Amount, Amount)>> = BTreeMap::new();
    let mut out = Vec::new();
    for (moment, _, at, fact) in facts {
        let sales: Vec<usize> = match fact {
            Fact::Settled(event) => {
                let changed = &settled[*event];
                for s in changed {
                    states.insert(s.sale, *s);
                }
                changed.iter().map(|s| s.sale).collect()
            }
            Fact::Cost(sale, lot, cost) => {
                costs.entry(*sale).or_default().entry(*lot).or_default().0 += *cost;
                vec![*sale]
            }
        };

        for sale in sales {
            let (Some(state), Some(lots)) = (states.get(&sale), costs.get_mut(&sale)) else {
                continue;
            };
            for (lot, (cost, booked)) in lots {
                let due = share(*cost, state.income, state.amount);
                out.push(CostRow {
                    at: at.clone(),
                    moment: *moment,
                    lot: *lot,
                    kind: GoodsCostKind::Used,
                    amount: due - *booked,
                    contract: Some(key.contract.id()),
                    paid_on: None,
                    paid_by: None,
                });
                *booked = due;
            }
        }
    }
    out
}

/// What of the item is used, or sold without a debt of the buyer (a retail sale): at once.
pub fn used_rows(
    ctx: &ReadCtx<'_>,
    timeline: &Timeline,
    item: Id,
    recorders: &[Id],
    goods: &mut Goods<'_, '_>,
) -> Result<Vec<CostRow>> {
    let mut out = Vec::new();
    for recorder in recorders {
        let on_credit = sale_deal_of(ctx, recorder)?.is_some();
        for issue in goods.issued(recorder)? {
            let at_once = issue.fate == Fate::Used || (issue.fate == Fate::Sold && !on_credit);
            if at_once && issue.lot.item == item {
                out.push(at_once_row(issue.at, issue.lot, issue.cost));
            }
        }
        for back in goods.brought_back(recorder)? {
            if back.at.row.dim(module_sdk_ledger::stock::STOCK_VALUED.item)
                == Some(&item.to_string())
                && came_back_at_once(ctx, &back)?
            {
                for (lot, cost) in back.lots {
                    out.push(at_once_row(back.at.clone(), lot, -cost));
                }
            }
        }
    }
    out.retain(|r| general_on(timeline, r.moment.date));
    Ok(kept(out))
}

/// Whether the return takes back a cost that was used at once: of a retail sale, or of goods at
/// the average cost whose sale the return does not name.
fn came_back_at_once(ctx: &ReadCtx<'_>, back: &BroughtBack) -> Result<bool> {
    Ok(match back.sale {
        Some(sale) => sale_deal_of(ctx, &sale)?.is_none(),
        None => back.lots.iter().all(|(lot, _)| lot.batch.is_none()),
    })
}

fn at_once_row(at: StoredMovement, lot: Lot, amount: Amount) -> CostRow {
    CostRow {
        moment: at.moment,
        at,
        lot,
        kind: GoodsCostKind::Used,
        amount,
        contract: None,
        paid_on: None,
        paid_by: None,
    }
}

/// The contracts and the documents of the items: what their rows depend on.
#[derive(Default)]
pub struct Touched {
    pub suppliers: Vec<DealKey>,
    pub buyers: Vec<BuyerKey>,
}

impl Touched {
    /// Adds the contracts the documents settle.
    pub fn add(&mut self, ctx: &ReadCtx<'_>, recorders: &[Id]) -> Result<()> {
        for recorder in recorders {
            self.suppliers.extend(deals_of(ctx, recorder)?);
            self.buyers.extend(buyer_deals_of(ctx, recorder)?);
        }
        self.unique();
        Ok(())
    }

    pub fn unique(&mut self) {
        let mut seen = HashSet::new();
        self.suppliers.retain(|k| seen.insert(*k));
        let mut seen = HashSet::new();
        self.buyers.retain(|k| seen.insert(*k));
    }
}

/// The rows of the pool through the day `last`, counted from the documents: the closed periods of
/// a database of an earlier release, where the register holds none.
pub fn rows_through(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    items: &[Id],
    last: Date,
) -> Result<Vec<CostRow>> {
    let through = MomentBound::end_of_day(last);
    let mut goods = Goods::of(ctx, org);
    let mut touched = Touched::default();
    let mut out = Vec::new();
    for item in items {
        let recorders = recorders_of_item(ctx, org, Ref::new(*item), None, Some(through))?;
        touched.add(ctx, &recorders)?;
        out.extend(used_rows(ctx, timeline, *item, &recorders, &mut goods)?);
    }
    for key in touched.suppliers {
        out.extend(paid_rows(ctx, org, key, &mut goods)?);
    }
    for key in touched.buyers {
        out.extend(sold_rows(ctx, org, timeline, key, &mut goods)?);
    }
    out.extend(opening_rows(ctx, org)?);
    out.retain(|r| r.moment.date <= last && items.contains(&r.lot.item));
    out.sort_by_key(CostRow::order);
    Ok(out)
}

/// The items whose goods are of the pool.
pub fn items_of(ctx: &ReadCtx<'_>, org: &Id, pool: Pool) -> Result<Vec<Id>> {
    match pool {
        Pool::Item(item) => Ok(vec![item]),
        Pool::Batch(batch) => {
            let received = Goods::of(ctx, org).received(&batch)?;
            Ok(received.iter().map(|(lot, _)| lot.item).collect())
        }
    }
}

/// The goods of the opening balances: paid for before the program, but for the debts to suppliers
/// entered with them (their payment is an expense of its own date).
pub fn opening_rows(ctx: &ReadCtx<'_>, org: &Id) -> Result<Vec<CostRow>> {
    let mut goods = Goods::of(ctx, org);
    let mut stock: Vec<(StoredMovement, Lots)> = Vec::new();
    let mut debt = Amount::ZERO;
    for doc in ctx.all_documents(&DocFilter {
        types: Some(vec![OPENING_BALANCE.to_string()]),
        org: Some(*org),
        ..DocFilter::default()
    })? {
        let movements = ctx.recorder_movements(&doc.id)?;
        let currencies = ctx.currencies();
        for m in &movements {
            if m.register == SettlementRecord::CODE {
                let r = SettlementRecord::from_movement_in(m, &currencies)?;
                if r.side == Side::Supplier && m.sign > 0 {
                    debt += r.amount;
                }
            }
        }

        let lots = goods.received(&doc.id)?;
        let first = movements
            .into_iter()
            .find(|m| valued_register(ctx.app(), &m.register).is_some());
        if let Some(at) = first {
            stock.push((at, lots));
        }
    }

    let whole: Amount = stock
        .iter()
        .flat_map(|(_, lots)| lots.iter().map(|(_, cost)| *cost))
        .sum();
    let paid = (whole - debt).max_of(Amount::ZERO);

    let mut out = Vec::new();
    for (at, lots) in stock {
        for (lot, cost) in lots {
            out.push(CostRow {
                moment: at.moment,
                at: at.clone(),
                lot,
                kind: GoodsCostKind::Paid,
                amount: share(cost, paid, whole),
                contract: None,
                paid_on: None,
                paid_by: None,
            });
        }
    }
    with_moved(ctx, org, &mut goods, kept(out))
}

/// Every item of the stock.
pub fn every_item(ctx: &ReadCtx<'_>, org: &Id) -> Result<BTreeSet<Id>> {
    let mut out = BTreeSet::new();
    for register in valued_registers(ctx.app()) {
        for m in ctx.movements(&MovementQuery::new(register.register, *org))? {
            out.extend(module_sdk_ledger::stored_id(
                m.row.dim(register.item),
                "вимір «Номенклатура»",
            )?);
        }
    }
    Ok(out)
}
