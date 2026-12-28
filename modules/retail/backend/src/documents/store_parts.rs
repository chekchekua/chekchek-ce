//! What the goods of a store at sale prices (282 / 285) were bought as. Such a store keeps no
//! batches, so the goods of an item in a store are the [`StockParts`] of the core, replayed over the
//! movements of `retail.stock`: a receipt brings what it was bought as, every issue takes its
//! proportion, and an untaxed sale takes the goods bought for an untaxed use first.
//!
//! The liabilities of п. 198.5 ПКУ read them: those of the sales without VAT of a Z-report and those
//! of a shortage. Their base is «вартість придбання» (п. 189.1 ПКУ) of the goods «придбаних з
//! податком на додану вартість», which the average markup percentage does not give.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use module_sdk_ledger::Cap;
use module_sdk_ledger::acc;
use module_sdk_ledger::catalog::CatalogFilter;
use module_sdk_ledger::core_catalogs::{WarehouseData, WarehouseKind};
use module_sdk_ledger::kernel::dates::next_day;
use module_sdk_ledger::kinds::{Item, Warehouse};
use module_sdk_ledger::posting::memo::{CallMemo, remember};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::stock::vat_parts::{IssueKind, Pool, StockParts, Taken};
use module_sdk_ledger::typed::{AnyDocRef, Kind, Ref, RegisterRecord};
use module_sdk_ledger::vat::VatRate;
use module_sdk_ledger::vat::compensated::{base_of_pool, issued_parts, received_parts};
use module_sdk_ledger::vat::conditional::Use;

use super::retail_opening::{RETAIL_OPENING, RetailOpeningTables};
use super::retail_regrading_offset::{OffsetTables, RETAIL_REGRADING_OFFSET};
use super::retail_sales_report::{LineKind, ZLine};
use crate::registers::{RetailSalesRecord, RetailStockRecord, ReturnAttrs};

/// Whether a line sells goods without VAT, so that п. 198.5 ПКУ asks what they were bought as.
pub(super) fn is_untaxed(line: &ZLine) -> bool {
    !line.service && line.kind != LineKind::EarlierReturn && sells_untaxed(line.rate)
}

/// Whether a sale at `rate` is a use of the goods in untaxed operations.
fn sells_untaxed(rate: VatRate) -> bool {
    Use::of_supply_rate(Some(rate)).is_some()
}

/// What a Z-report did with one item on one day.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Shift {
    /// Sold without VAT by rate, less the returns of the same day.
    pub(super) untaxed: BTreeMap<VatRate, Qty>,
    /// Sold with VAT, less the returns of the same day.
    taxed: Qty,
    /// Brought back by customers from the sales of earlier days.
    returned: Qty,
}

/// The goods of an item that a posted Z-report sold without VAT.
pub(crate) struct SoldUntaxed {
    pub(crate) report: Id,
    pub(crate) day: Date,
    /// By the rate of the sale.
    pub(crate) taken: BTreeMap<VatRate, Taken>,
}

impl Shift {
    pub(super) fn of(lines: &[ZLine], item: Ref<Item>, day: Date) -> Shift {
        let mut shift = Shift::default();
        for line in lines
            .iter()
            .filter(|line| line.item == Some(item) && line.day == day && !line.service)
        {
            shift.add(line.kind, line.rate, line.qty);
        }
        shift
    }

    fn add(&mut self, kind: LineKind, rate: VatRate, qty: Qty) {
        let sold = match kind {
            LineKind::Sale => qty,
            LineKind::SameDayReturn => -qty,
            LineKind::EarlierReturn => {
                self.returned += qty;
                return;
            }
        };
        if sells_untaxed(rate) {
            *self.untaxed.entry(rate).or_default() += sold;
        } else {
            self.taxed += sold;
        }
    }

    /// Adds a movement of `retail.sales`, the line of a report already posted.
    fn add_booked(&mut self, movement: &StoredMovement) -> Result<()> {
        let record = RetailSalesRecord::from_reg_row(&movement.row)?;
        let kind = if movement.sign > 0 {
            LineKind::Sale
        } else {
            let returned: Option<ReturnAttrs> = movement
                .attrs
                .clone()
                .map(serde_json::from_value)
                .transpose()?;
            match returned {
                Some(returned) if returned.sale_date < movement.moment.date => {
                    LineKind::EarlierReturn
                }
                _ => LineKind::SameDayReturn,
            }
        };
        let rate = record.rate.ok_or_else(|| {
            Error::internal(format!(
                "a movement of retail.sales without a rate: {}",
                movement.recorder_id
            ))
        })?;
        self.add(kind, rate, record.qty);
        Ok(())
    }
}

/// The goods of an item in one store.
#[derive(Debug, Default)]
pub(super) struct Shelf {
    parts: StockParts,
    /// All that the store sold: what a customer brings back is in its proportion.
    sold: StockParts,
}

impl Shelf {
    fn sell(&mut self, kind: IssueKind, qty: Qty) -> Taken {
        let taken = self.parts.issue(kind, qty);
        self.sold.give_back(&taken);
        taken
    }

    /// Writes `qty` off (a shortage, spoilage): in proportion, as every issue.
    pub(super) fn write_off(&mut self, qty: Qty) -> Taken {
        self.parts.issue(IssueKind::Taxed, qty)
    }

    /// `qty` more of the goods as they are in the store, at their average purchase cost.
    fn alike(&self, qty: Qty) -> Result<Taken> {
        let mut goods = self.parts.clone();
        let mut found = goods.issue(IssueKind::Taxed, self.parts.qty());
        let weights: Vec<_> = found
            .pools
            .iter()
            .map(|goods| goods.qty.decimal())
            .collect();
        let shares = Qty::allocate(qty, &weights).map_err(|e| Error::internal(e.to_string()))?;
        for (goods, qty) in found.pools.iter_mut().zip(shares) {
            goods.cost = qty.share_of(goods.qty, goods.cost);
            goods.qty = qty;
        }
        Ok(found)
    }

    fn take_back(&mut self, qty: Qty) {
        let mut back = self.sold.issue(IssueKind::Taxed, qty);
        // More came back than the program saw sold: the goods have no purchase cost.
        back.short = Qty::ZERO;
        self.parts.give_back(&back);
    }

    /// The sales of a Z-report: those without VAT first, as the rows of a document see the stock
    /// before it. Returns what they took, by rate.
    pub(super) fn sell_shift(&mut self, shift: &Shift) -> BTreeMap<VatRate, Taken> {
        let untaxed = shift
            .untaxed
            .iter()
            .map(|(rate, qty)| (*rate, self.sell(IssueKind::Untaxed, *qty)))
            .collect();
        self.sell(IssueKind::Taxed, shift.taxed);
        self.take_back(shift.returned);
        untaxed
    }
}

/// A movement of the quantity of an item by a document: into a store or out of it.
struct Moved {
    store: Ref<Warehouse>,
    receipt: bool,
    qty: Qty,
}

/// What a document brought into the stores.
#[derive(Clone)]
enum Receipt {
    /// It offsets a regrading: the found goods take the place of others on 282 and have no purchase
    /// of their own.
    Offset(Rc<Document>),
    /// The opening balance of a store: the cost of its rows.
    Opening(Rc<BTreeMap<Ref<Item>, Amount>>),
    /// The debits of 282 other than the markup, by its analytics.
    Entries(Rc<HashMap<[Option<String>; 3], Amount>>),
}

/// The key of a [`Receipt`] in the memo of a pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(transparent)]
struct ReceiptOf(Id);

/// The goods of an item, by store.
pub(super) type Shelves = BTreeMap<Ref<Warehouse>, Shelf>;

/// The steps of the history of an item: what a document did at one moment.
type Steps<T> = BTreeMap<(Moment, Id), T>;

/// The cost of the goods that `came` with the credit.
fn credited(came: &Taken) -> Amount {
    came.pools.iter().filter_map(base_of_pool).sum()
}

/// The goods of the stores of an organization before a document, or through a day.
///
/// The history is read from the registers, by the key of a store and an item: a Z-report asks for
/// every item it sells without VAT, and there is a report for every day. What a receipt says is read
/// once for all its items.
pub(crate) struct StoreParts<'a> {
    ctx: &'a dyn PostingReads,
    org: Id,
    /// The history is read up to this moment.
    at: Moment,
    /// The document whose own movements are left out.
    own: Option<Id>,
    /// The warehouses of the stores, read once: they are the same for every item.
    shops: Option<Vec<Id>>,
    /// The documents that brought an item to the stores, with the cost that bore the credit.
    receipts: BTreeMap<Ref<Item>, Vec<(AnyDocRef, Amount)>>,
    _memo: CallMemo,
}

impl<'a> StoreParts<'a> {
    pub(super) fn new(ctx: &'a dyn PostingReads, doc: &'a Document) -> StoreParts<'a> {
        Self::at(ctx, doc.org, doc.moment(), Some(AnyDocRef(doc.id)))
    }

    /// The goods of the stores of `org` at the end of `day`.
    pub(crate) fn through(ctx: &'a dyn PostingReads, org: Id, day: Date) -> StoreParts<'a> {
        Self::at(ctx, org, Moment::start_of(next_day(day)), None)
    }

    fn at(
        ctx: &'a dyn PostingReads,
        org: Id,
        at: Moment,
        own: Option<AnyDocRef>,
    ) -> StoreParts<'a> {
        StoreParts {
            ctx,
            org,
            at,
            own: own.map(|doc| doc.0),
            shops: None,
            receipts: BTreeMap::new(),
            _memo: CallMemo::enter(ctx),
        }
    }

    /// The documents that brought `item` to the stores, with the cost that bore the credit: of the
    /// item read last ([`StoreParts::before`]).
    pub(super) fn receipts(&self, item: Ref<Item>) -> &[(AnyDocRef, Amount)] {
        match self.receipts.get(&item) {
            Some(receipts) => receipts,
            None => &[],
        }
    }

    /// The goods of `item` before the document.
    pub(super) fn before(&mut self, item: Ref<Item>) -> Result<Shelves> {
        self.replay(item, &BTreeSet::new(), &mut |_, _| {})
    }

    /// What the posted Z-reports sold of `item` without VAT.
    pub(crate) fn sold_untaxed(&mut self, item: Ref<Item>) -> Result<Vec<SoldUntaxed>> {
        let mut sold = Vec::new();
        let steps = self.movements(item)?;
        self.walk(item, steps, &mut |_, _| {}, &mut |sale| sold.push(sale))?;
        Ok(sold)
    }

    /// The quantities of `item` that purchases brought straight into the stores.
    pub(crate) fn purchases(&mut self, item: Ref<Item>) -> Result<Vec<(Id, Qty)>> {
        let mut out = Vec::new();
        for ((_, document), moved) in self.movements(item)? {
            let purchase = self.ctx.document_type_of(&document)?.is_some_and(|code| {
                self.ctx
                    .app()
                    .document_has(&code, Cap::Supply(Side::Supplier))
            });
            if purchase {
                out.extend(
                    moved
                        .iter()
                        .filter(|m| m.receipt)
                        .map(|m| (document, m.qty)),
                );
            }
        }
        Ok(out)
    }

    /// Replays the movements of `item` in the stores before the document and calls `own` on each of
    /// its own `days`: a Z-report sells on the days of its checks.
    pub(super) fn replay(
        &mut self,
        item: Ref<Item>,
        days: &BTreeSet<Date>,
        own: &mut dyn FnMut(Date, &mut Shelves),
    ) -> Result<Shelves> {
        let mut steps = self.movements(item)?;
        if let Some(document) = self.own {
            for day in days {
                steps.insert((Moment::new(*day, self.at.seq), document), Vec::new());
            }
        }
        self.walk(item, steps, own, &mut |_| {})
    }

    /// Replays `steps` and calls `sold` on what every posted Z-report sold.
    fn walk(
        &mut self,
        item: Ref<Item>,
        steps: Steps<Vec<Moved>>,
        own: &mut dyn FnMut(Date, &mut Shelves),
        sold: &mut dyn FnMut(SoldUntaxed),
    ) -> Result<Shelves> {
        let shifts = self.shifts(item)?;
        let mut from_warehouses = None;
        let mut receipts = Vec::new();

        let mut shelves = Shelves::new();
        for ((moment, document), moved) in steps {
            if Some(document) == self.own {
                own(moment.date, &mut shelves);
                continue;
            }
            if let Some(shift) = shifts.get(&(moment, document)) {
                if let Some(store) = moved.first().map(|m| m.store) {
                    let taken = shelves.entry(store).or_default().sell_shift(shift);
                    sold(SoldUntaxed {
                        report: document,
                        day: moment.date,
                        taken,
                    });
                }
                continue;
            }

            let mut left = Taken::default();
            for m in moved.iter().filter(|m| !m.receipt) {
                left = shelves.entry(m.store).or_default().write_off(m.qty);
            }
            for m in moved.iter().filter(|m| m.receipt) {
                let came = if left.qty().is_positive() {
                    left.scaled(m.qty)
                } else if let Receipt::Offset(offset) = self.receipt(document)? {
                    let shelf = shelves.entry(m.store).or_default();
                    if shelf.parts.qty().is_positive() {
                        shelf.alike(m.qty)?
                    } else {
                        self.instead_of_missing(&offset, item, m.store)?
                    }
                } else {
                    let came = self.came(document, item, m, &mut from_warehouses)?;
                    receipts.push((AnyDocRef(document), credited(&came)));
                    came
                };
                shelves.entry(m.store).or_default().parts.give_back(&came);
            }
        }
        self.receipts.insert(item, receipts);
        Ok(shelves)
    }

    /// What `document` brought into the stores, read once for all its items.
    fn receipt(&self, document: Id) -> Result<Receipt> {
        remember(self.ctx, ReceiptOf(document), || {
            self.read_receipt(document)
        })
    }

    fn read_receipt(&self, document: Id) -> Result<Receipt> {
        let doc_type = self.ctx.document_type_of(&document)?;
        let kept = match doc_type.as_deref() {
            Some(RETAIL_REGRADING_OFFSET | RETAIL_OPENING) => self.ctx.document_opt(&document)?,
            _ => None,
        };
        if let Some(kept) = kept {
            if doc_type.as_deref() == Some(RETAIL_REGRADING_OFFSET) {
                return Ok(Receipt::Offset(Rc::new(kept)));
            }
            let mut costs = BTreeMap::new();
            for row in kept.table(RetailOpeningTables::F.goods)? {
                if let Some(item) = row.item {
                    *costs.entry(item).or_default() += row.cost;
                }
            }
            return Ok(Receipt::Opening(Rc::new(costs)));
        }

        let mut shelved: HashMap<_, Amount> = HashMap::new();
        for stored in self.ctx.recorder_entries(&document)? {
            let entry = stored.entry;
            if acc::GOODS_IN_RETAIL.is(&entry.dr)
                && !acc::TRADE_MARKUP.is(&entry.cr)
                && !acc::GOODS_IN_RETAIL.is(&entry.cr)
            {
                *shelved.entry(entry.dr_sub).or_default() += entry.amount;
            }
        }
        Ok(Receipt::Entries(Rc::new(shelved)))
    }

    /// The found goods of an item the store had none of: what the missing goods they replace were
    /// bought as.
    fn instead_of_missing(
        &self,
        offset: &Document,
        found: Ref<Item>,
        store: Ref<Warehouse>,
    ) -> Result<Taken> {
        let mut came = StockParts::default();
        for pair in offset.table_draft(OffsetTables::F.pairs).strict()? {
            let (Some(missing), Some(qty)) = (pair.shortage_item, pair.qty) else {
                continue;
            };
            if pair.surplus_item != Some(found) {
                continue;
            }
            let mut shelves = StoreParts::new(self.ctx, offset).before(missing)?;
            came.give_back(&shelves.entry(store).or_default().write_off(qty));
        }
        let qty = came.qty();
        Ok(came.issue(IssueKind::Taxed, qty))
    }

    /// The warehouses of the stores, also of those marked for deletion: their goods may have moved to
    /// another store.
    fn shops(&mut self) -> Result<&[Id]> {
        let shops = match self.shops.take() {
            Some(read) => read,
            None => self.read_shops()?,
        };
        Ok(self.shops.insert(shops))
    }

    fn read_shops(&self) -> Result<Vec<Id>> {
        let mut filter = CatalogFilter {
            catalog_type: Warehouse::CODE.to_string(),
            include_deleted: true,
            ..Default::default()
        };
        filter.data_in.insert(
            WarehouseData::F.kind.name().to_string(),
            vec![Value::from(WarehouseKind::Retail.code())],
        );
        let (warehouses, _) = self.ctx.catalog_list(&filter)?;
        Ok(warehouses.iter().map(|warehouse| warehouse.id).collect())
    }

    /// The movements of `item` in the stores before the document in `register`, whose first
    /// dimensions are the store and the item.
    fn booked(
        &mut self,
        register: &str,
        (store, of_item): (&str, &str),
        item: Ref<Item>,
    ) -> Result<Vec<StoredMovement>> {
        let filter = DimFilter::new()
            .is_in(store, self.shops()?)
            .eq(of_item, item.id());
        let mut query = MovementQuery::new(register, self.org)
            .filter(filter)
            .through(MomentBound::Before(self.at));
        if let Some(own) = self.own {
            query = query.exclude_recorder(own);
        }
        self.ctx.movements(&query)
    }

    /// What the earlier Z-reports did with `item`.
    fn shifts(&mut self, item: Ref<Item>) -> Result<Steps<Shift>> {
        let f = RetailSalesRecord::F;
        let key = (f.warehouse.name(), f.item.name());
        let mut shifts: Steps<Shift> = BTreeMap::new();
        for m in self.booked(RetailSalesRecord::CODE, key, item)? {
            let shift = shifts.entry((m.moment, m.recorder_id)).or_default();
            shift.add_booked(&m)?;
        }
        Ok(shifts)
    }

    /// The movements of the quantity of `item` in the stores before the document, in order.
    fn movements(&mut self, item: Ref<Item>) -> Result<Steps<Vec<Moved>>> {
        let f = RetailStockRecord::F;
        let key = (f.warehouse.name(), f.item.name());
        let mut steps: Steps<Vec<Moved>> = BTreeMap::new();
        for m in self.booked(RetailStockRecord::CODE, key, item)? {
            let row = RetailStockRecord::from_reg_row(&m.row)?;
            // A revaluation moves the sale value only.
            let Some(store) = row.warehouse.filter(|_| !row.qty.is_zero()) else {
                continue;
            };
            let receipt = m.sign > 0;
            let moved = steps.entry((m.moment, m.recorder_id)).or_default();
            // The rows of one item in a document are one movement of its goods.
            match moved
                .iter_mut()
                .find(|other| other.store == store && other.receipt == receipt)
            {
                Some(same) => same.qty += row.qty,
                None => moved.push(Moved {
                    store,
                    receipt,
                    qty: row.qty,
                }),
            }
        }
        Ok(steps)
    }

    /// What `document` brought into a store: the parts it took out of a warehouse, or those of its
    /// purchase.
    fn came(
        &self,
        document: Id,
        item: Ref<Item>,
        moved: &Moved,
        from_warehouses: &mut Option<BTreeMap<Id, Taken>>,
    ) -> Result<Taken> {
        let cost = self.cost_on_282(document, item, moved.store)?;
        let from_warehouses = match from_warehouses {
            Some(read) => read,
            None => from_warehouses.insert(issued_parts(self.ctx, &self.org, item, self.at)?),
        };
        let Some(taken) = from_warehouses.get(&document) else {
            return received_parts(self.ctx, AnyDocRef(document), item, (moved.qty, cost));
        };

        let mut came = taken.scaled(moved.qty);
        // The units the warehouse issued beyond its stock: the rate of the card decides, at their
        // share of the cost of the transfer.
        let unknown = came.short;
        came.short = Qty::ZERO;
        let mut parts = StockParts::default();
        parts.give_back(&came);
        parts.receive(Pool::Credited, unknown, unknown.share_of(moved.qty, cost));
        came.pools = parts.pools().to_vec();
        Ok(came)
    }

    /// The cost at which `document` brought `item` into `store`: the cost of the row of an opening
    /// balance, else the sum of the debits of 282 other than the markup. Goods booked with no such
    /// row or debit came at no cost.
    fn cost_on_282(&self, document: Id, item: Ref<Item>, store: Ref<Warehouse>) -> Result<Amount> {
        let cost = match self.receipt(document)? {
            Receipt::Opening(costs) => costs.get(&item).into_iter().copied().sum(),
            Receipt::Entries(shelved) => {
                let on_shelf = acc::GOODS_IN_RETAIL.with((Some(item), Some(store)));
                shelved.get(on_shelf.subs()).into_iter().copied().sum()
            }
            Receipt::Offset(_) => Amount::ZERO,
        };
        Ok(cost)
    }
}
