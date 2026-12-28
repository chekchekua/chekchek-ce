//! What a document did with the goods of the stock: received, sold, used, returned. The cost is
//! the one the costing of the stock wrote; the module counts none of its own.

use std::collections::{HashMap, HashSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::invariants::is_stock_account;
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::stock::{
    ADJUSTS_RECORDER, ARRIVED, COSTING, COVER_OF, COVER_TO, RETURN_OF, TRANSFER_TO, ValuedRegister,
    method_of, valued_register, valued_registers,
};
use module_sdk_ledger::typed::{AnyDocRef, Ref};

use crate::domain::payment_matching::split;

/// Goods whose payment and use are compared: a receipt (the batch of the stock: ФІФО, the
/// identified cost) or an item at the average cost, whose issues name no batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Pool {
    Batch(Id),
    Item(Id),
}

/// The goods of one item in one pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Lot {
    /// The receipt; none for an item at the average cost.
    pub batch: Option<Id>,
    pub item: Id,
}

impl Lot {
    pub fn pool(self) -> Pool {
        match self.batch {
            Some(batch) => Pool::Batch(batch),
            None => Pool::Item(self.item),
        }
    }
}

/// Amounts by lots.
pub type Lots = Vec<(Lot, Amount)>;

/// What became of goods issued from the stock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    /// Sold: рах. 90, 943 (Інструкція № 291).
    Sold,
    /// Used in the business: production, the expenses of the period, a part of other goods.
    Used,
    /// Returned to the supplier.
    ReturnedToSupplier,
    /// Handed over to a shop that keeps its goods at sale prices (рах. 282).
    ToShop,
    /// Lost, spoiled, given away, taken by the entrepreneur: no expense (Порядок № 261 графа 6
    /// has only what is sold or used).
    Neither,
}

/// The cost of goods of one lot that a document issued.
#[derive(Debug, Clone)]
pub struct Issue {
    pub at: StoredMovement,
    pub lot: Lot,
    pub fate: Fate,
    /// Negative: a correction that takes the cost back.
    pub cost: Amount,
}

/// Goods of a receipt that went back to the supplier or became cheaper.
#[derive(Debug, Clone, Copy)]
pub struct Gone {
    pub lot: Lot,
    pub cost: Amount,
    /// The part of the cost that is of goods already sold or used: a price cut only.
    pub used: Amount,
}

/// Goods that a buyer returned.
#[derive(Debug, Clone)]
pub struct BroughtBack {
    pub at: StoredMovement,
    /// The sale at whose cost they came back; none for a return without a sale.
    pub sale: Option<Id>,
    pub lots: Lots,
}

/// The movements of the goods of the documents, read once a run.
pub struct Goods<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    org: &'a Id,
    /// The types of a buyer's return.
    returns: Vec<String>,
    /// The lots of the goods a buyer returned, by the lot that the return opened.
    resolved: HashMap<Lot, Option<Lots>>,
}

/// A movement of a valued register.
struct Row {
    at: StoredMovement,
    lot: Lot,
    amount: Amount,
}

impl<'a, 'c> Goods<'a, 'c> {
    pub fn of(ctx: &'a ReadCtx<'c>, org: &'a Id) -> Self {
        Goods {
            ctx,
            org,
            returns: ctx.app().documents_with(Cap::SupplyReturn(Side::Customer)),
            resolved: HashMap::new(),
        }
    }

    fn rows(&self, recorder: &Id) -> Result<Vec<Row>> {
        let mut out = Vec::new();
        for m in self.ctx.recorder_movements(recorder)? {
            if let Some(register) = valued_register(self.ctx.app(), &m.register) {
                out.extend(row(register, m)?);
            }
        }
        Ok(out)
    }

    /// The cost of the goods a purchase brought into the stock.
    pub fn received(&mut self, recorder: &Id) -> Result<Lots> {
        let mut out = Vec::new();
        for r in self.rows(recorder)? {
            if r.at.sign < 0 || marked(&r.at, &[ARRIVED, COVER_TO, RETURN_OF, ADJUSTS_RECORDER]) {
                continue;
            }
            add(&mut out, self.kept(&r)?, r.amount);
        }
        out.retain(|(_, cost)| cost.is_positive());
        Ok(out)
    }

    /// The lot of a receipt: a batch is kept only where the issues of the item name it.
    fn kept(&self, r: &Row) -> Result<Lot> {
        let average = InventoryMethod::Average
            == method_of(self.ctx, self.org, Ref::new(r.lot.item), r.at.moment.date)?;
        Ok(Lot {
            batch: r.lot.batch.filter(|_| !average),
            ..r.lot
        })
    }

    /// What the document issued.
    pub fn issued(&mut self, recorder: &Id) -> Result<Vec<Issue>> {
        let rows: Vec<Row> = self
            .rows(recorder)?
            .into_iter()
            .filter(|r| is_issue(&r.at))
            .collect();
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let entries = self.ctx.recorder_entries(recorder)?;
        let chart = self.ctx.chart()?;
        let mut out = Vec::new();
        for r in rows {
            let entry = entries
                .iter()
                .find(|e| e.source.as_str() == COSTING && e.line_no == r.at.line_no);
            let fate = match entry {
                Some(e) => fate(&chart, &e.entry),
                None => Fate::Neither,
            };
            let cost = if r.at.sign < 0 { r.amount } else { -r.amount };
            for (lot, cost) in self.lots(r.lot, cost)? {
                out.push(Issue {
                    at: r.at.clone(),
                    lot,
                    fate,
                    cost,
                });
            }
        }
        Ok(out)
    }

    /// What the document took of the cost of the goods of `receipt`: a return to the supplier, or
    /// a price cut, which is also of the goods gone since.
    pub fn lowered(&mut self, recorder: &Id, receipt: Option<AnyDocRef>) -> Result<Vec<Gone>> {
        let returned: Vec<Gone> = self
            .issued(recorder)?
            .iter()
            .filter(|i| i.fate == Fate::ReturnedToSupplier)
            .map(|i| Gone {
                lot: i.lot,
                cost: i.cost,
                used: Amount::ZERO,
            })
            .collect();
        if !returned.is_empty() {
            return Ok(returned);
        }

        let mut out = Vec::new();
        for r in self.rows(recorder)? {
            if r.at.sign < 0 && r.at.source.as_str() != COSTING {
                out.push(Gone {
                    lot: self.kept(&r)?,
                    cost: r.amount,
                    used: Amount::ZERO,
                });
            }
        }
        let lots = match receipt {
            Some(receipt) => self.received(&receipt.id())?,
            None => Vec::new(),
        };
        let chart = self.ctx.chart()?;
        for stored in self.ctx.recorder_entries(recorder)? {
            let Some((amount, used)) = cheaper_gone(&chart, &stored.entry) else {
                continue;
            };
            let of_item: Lots = lots
                .iter()
                .filter(|(lot, _)| names(&stored.entry, lot.item))
                .copied()
                .collect();
            let lots = if of_item.is_empty() { &lots } else { &of_item };
            for (lot, cost) in spread(amount, lots) {
                let used = if used { cost } else { Amount::ZERO };
                out.push(Gone { lot, cost, used });
            }
        }
        Ok(out)
    }

    /// The goods that the document of a buyer's return brought back.
    pub fn brought_back(&mut self, recorder: &Id) -> Result<Vec<BroughtBack>> {
        if !self.is_return(recorder)? {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for r in self.rows(recorder)? {
            if r.at.sign < 0 {
                continue;
            }
            let sale = sale_of(&r.at)?;
            let opened = Lot {
                batch: Some(*recorder),
                item: r.lot.item,
            };
            let lots = match self.of_return(opened)? {
                Some(lots) if sale.is_some() => spread(r.amount, &lots),
                Some(_) | None => vec![(self.kept(&r)?, r.amount)],
            };
            out.push(BroughtBack {
                sale,
                lots,
                at: r.at,
            });
        }
        Ok(out)
    }

    fn is_return(&self, recorder: &Id) -> Result<bool> {
        Ok(self
            .ctx
            .document_opt(recorder)?
            .is_some_and(|d| self.returns.contains(&d.doc_type)))
    }

    /// The lots of issued goods: those a buyer returned are of the lots of their sale.
    pub fn lots(&mut self, own: Lot, cost: Amount) -> Result<Lots> {
        Ok(match self.of_return(own)? {
            Some(lots) => spread(cost, &lots),
            None => vec![(own, cost)],
        })
    }

    /// The lots of the goods of a batch that a buyer's return opened, `None` for any other lot.
    fn of_return(&mut self, opened: Lot) -> Result<Option<Lots>> {
        let Some(batch) = opened.batch else {
            return Ok(None);
        };
        if let Some(known) = self.resolved.get(&opened) {
            return Ok(known.clone());
        }

        let item = opened.item;
        let mut lots = Vec::new();
        if self.is_return(&batch)? {
            let mut sales = Vec::new();
            for r in self.rows(&batch)?.iter().filter(|r| r.lot.item == item) {
                sales.extend(sale_of(&r.at)?);
            }
            // A sale is before its return, so the search ends.
            for sale in sales {
                for issue in self.issued(&sale)? {
                    if issue.lot.item == item && issue.fate == Fate::Sold {
                        add(&mut lots, issue.lot, issue.cost);
                    }
                }
            }
            lots.retain(|(_, cost)| cost.is_positive());
        }
        let known = (!lots.is_empty()).then_some(lots);
        self.resolved.insert(opened, known.clone());
        Ok(known)
    }
}

/// The documents that moved the item in the stock, in time order.
pub fn recorders_of_item(
    ctx: &ReadCtx<'_>,
    org: &Id,
    item: Ref<Item>,
    after: Option<MomentBound>,
    through: Option<MomentBound>,
) -> Result<Vec<Id>> {
    let mut found: Vec<(Moment, Id)> = Vec::new();
    for register in valued_registers(ctx.app()) {
        let mut q = MovementQuery::new(register.register, *org)
            .filter(DimFilter::new().eq(register.item, item.id().to_string()));
        if let Some(after) = after {
            q = q.after(after);
        }
        if let Some(through) = through {
            q = q.through(through);
        }
        for m in ctx.movements(&q)? {
            found.push((m.moment, m.recorder_id));
        }
    }
    found.sort();
    let mut seen = HashSet::new();
    Ok(found
        .into_iter()
        .map(|(_, r)| r)
        .filter(|r| seen.insert(*r))
        .collect())
}

/// Adds the amount to its lot.
pub fn add(lots: &mut Lots, lot: Lot, amount: Amount) {
    match lots.iter_mut().find(|(l, _)| *l == lot) {
        Some((_, sum)) => *sum += amount,
        None => lots.push((lot, amount)),
    }
}

/// The amount over the lots in proportion to their cost.
fn spread(amount: Amount, lots: &Lots) -> Lots {
    let weights: Vec<Amount> = lots.iter().map(|(_, w)| *w).collect();
    lots.iter()
        .map(|(lot, _)| *lot)
        .zip(split(amount, &weights))
        .collect()
}

fn row(register: &ValuedRegister, m: StoredMovement) -> Result<Option<Row>> {
    let item = module_sdk_ledger::stored_id(m.row.dim(register.item), "вимір «Номенклатура»")?;
    let batch = module_sdk_ledger::stored_id(m.row.dim(register.batch), "вимір «Партія»")?;
    let amount = m.row.amount(register.amount)?;
    Ok(item.map(|item| Row {
        at: m,
        lot: Lot { batch, item },
        amount,
    }))
}

fn marked(m: &StoredMovement, keys: &[&str]) -> bool {
    m.attrs
        .as_ref()
        .is_some_and(|a| keys.iter().any(|k| a.get(*k).is_some()))
}

/// An issue the costing valued: not a transfer, whose goods stay in the stock, and not a receipt.
/// A correction of the cost of an issue has no quantity and may be of either sign.
fn is_issue(m: &StoredMovement) -> bool {
    m.source.as_str() == COSTING
        && !marked(
            m,
            &[TRANSFER_TO, ARRIVED, COVER_TO, RETURN_OF, ADJUSTS_RECORDER],
        )
        && (m.sign < 0 || marked(m, &[COVER_OF]))
}

/// The part of a price cut for goods gone from the stock and whether they were an expense: the red
/// reversal of the account they went to (Дт 902 Кт 631), or other income for the goods gone in an
/// earlier year (Дт 631 Кт 719).
fn cheaper_gone(chart: &Chart, entry: &GlEntry) -> Option<(Amount, bool)> {
    let supplier = |account: &str| {
        [acc::SUPPLIERS.code(), acc::FOREIGN_SUPPLIERS.code()]
            .iter()
            .any(|a| chart.is_under(account, a))
    };
    if supplier(entry.cr.code())
        && entry.amount.is_negative()
        && !acc::TAX_SETTLEMENTS.covers(&entry.dr)
    {
        let used = matches!(fate(chart, entry), Fate::Sold | Fate::Used);
        Some((-entry.amount, used))
    } else if supplier(entry.dr.code())
        && chart.is_under(entry.cr.code(), acc::OTHER_OPERATING_INCOME.code())
    {
        Some((entry.amount, true))
    } else {
        None
    }
}

/// Whether the analytics of the debit name the item.
fn names(entry: &GlEntry, item: Id) -> bool {
    let item = item.to_string();
    entry.dr_sub.iter().flatten().any(|s| *s == item)
}

fn sale_of(m: &StoredMovement) -> Result<Option<Id>> {
    let sale = m.attrs.as_ref().and_then(|a| a.get(RETURN_OF)?.as_str());
    module_sdk_ledger::stored_id(sale, "реалізація повернення")
}

/// What became of the goods by the debit of their entry. With the expenses by element (class 8)
/// it is the account that the document named.
fn fate(chart: &Chart, entry: &GlEntry) -> Fate {
    let dr = match &entry.origin {
        Some(named) => &named.account,
        None => &entry.dr,
    };
    let under = |accounts: &[&str]| accounts.iter().any(|a| chart.is_under(dr.code(), a));
    if under(&[
        acc::COST_OF_SALES.code(),
        acc::COST_OF_MATERIALS_SOLD.code(),
    ]) {
        Fate::Sold
    } else if under(&[acc::SUPPLIERS.code(), acc::FOREIGN_SUPPLIERS.code()]) {
        Fate::ReturnedToSupplier
    } else if under(&[acc::GOODS_IN_RETAIL.code()]) {
        Fate::ToShop
    } else if under(&[
        acc::PRODUCTION.code(),
        acc::OVERHEADS.code(),
        acc::ADMINISTRATIVE_EXPENSES.code(),
        acc::SELLING_EXPENSES.code(),
    ]) || is_stock_account(chart, dr.code())
    {
        Fate::Used
    } else {
        Fate::Neither
    }
}
