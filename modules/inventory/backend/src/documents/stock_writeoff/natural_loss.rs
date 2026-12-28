//! Natural loss of a warehouse write-off: with the reason «Природний убуток у межах норм», only
//! what the norms of the catalog «Норма природного убутку» allow is written off as natural loss;
//! the rest of the shortage is a shortage beyond the norms.
//!
//! - Положення № 879, розд. IV п. 4: «нестача запасів у межах установлених норм природного убутку,
//!   виявлена під час інвентаризації, списується …»; «За відсутності норм природного убутку втрата
//!   розглядається як нестача понад норму»; a shortage beyond the norms without culprits goes to
//!   the off-balance account (072, П(С)БО 9 п. 27).
//! - Наказ Мінторгу СРСР від 02.04.1987 № 88, дод. 4 п. 4: «Норми природного убутку застосовуються
//!   до товарів, відпущених зі складу за період між двома суміжними інвентаризаціями з врахуванням
//!   терміну їх зберігання»; by п. 3 they do not apply to goods received and issued without
//!   weighing (piece and packaged goods, as п. 7 Інструкції says for a shop).
//!
//! The norm is computed for every item separately (дод. 4 п. 8: «Розмір природного убутку
//! визначається для кожного товару окремо»), and only for the items short (п. 5). The base of a
//! warehouse norm is the quantity issued (`LossBase::WarehouseIssued`): the expense of the item in
//! the `stock` register of the warehouse after the previous count **of this item** (a count that
//! did not check it, such as a partial count of other goods, is not adjacent for it) through the
//! day of this count, excluding transfers between the warehouses of the enterprise and the
//! write-offs of shortages, spoilage and natural loss (they are losses, not issues). If the item
//! had no book balance on a day between the counts, its turnover up to that day is left out (п. 6
//! абз. 2). The allowed loss is `issued × percent / 100` to 0,001 of the unit. There is one norm
//! for the count: the natural loss that other posted write-offs of the same count took is
//! subtracted from it.

use crate::rules::notices::InventoryNotice;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::notice::Notice;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use module_sdk_ledger::core_catalogs::ItemData;
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::ports::natural_loss::norm_of_item;
use module_sdk_ledger::ports::{LossBase, LossNorm};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::{Kind, Ref, RegisterRecord, TypedRow};

use super::model::{
    NaturalLossLine, StockWriteoff, StockWriteoffHeader, StockWriteoffTables, WriteoffReason,
};
use crate::documents::inventory_count::{
    InventoryCount, InventoryCountHeader, InventoryCountTables,
};
use crate::documents::stock_surplus::StockSurplus;
use crate::documents::stock_transfer::StockTransfer;
use crate::model::catalogs::natural_loss_norm;
use crate::queries::book_balances::book_balances;

#[path = "natural_loss_kinds.rs"]
pub mod kinds;

/// The norm of one item of the calculation.
#[derive(Debug, Clone, PartialEq)]
pub struct NormCalc {
    pub norm: LossNorm,
    pub item: Ref<Item>,
    /// The date of the previous count of the item (`None` if it was never counted before).
    pub previous: Option<Date>,
    /// Quantity of the item issued between its counts.
    pub issued: Qty,
    /// Figures of the grain and petroleum product norms ([`kinds::Figures`]).
    pub figures: kinds::Figures,
    /// `issued × percent / 100`, to 0,001.
    pub allowed: Qty,
    /// Quantity of the item in the rows of the document.
    pub shortage: Qty,
    /// The natural loss of the item that other posted write-offs of the same count took.
    pub used_elsewhere: Qty,
    /// `min(allowed − used_elsewhere, shortage)`, not below zero.
    pub applied: Qty,
}

impl NormCalc {
    /// The norm with nothing counted yet.
    fn of(norm: &LossNorm, item: Ref<Item>, previous: Option<Date>) -> Self {
        NormCalc {
            norm: norm.clone(),
            item,
            previous,
            issued: Qty::ZERO,
            figures: kinds::Figures::default(),
            allowed: Qty::ZERO,
            shortage: Qty::ZERO,
            used_elsewhere: Qty::ZERO,
            applied: Qty::ZERO,
        }
    }

    /// The first day after the previous count of the item.
    fn from(&self) -> Date {
        // saturate: without a previous count, the movements are taken from the open start
        self.previous.map_or(dates::OPEN_START, dates::next_day)
    }
}

/// The calculation of a write-off with the reason «Природний убуток у межах норм».
#[derive(Debug, Clone, PartialEq)]
pub struct Calc {
    /// The count the write-off is entered «на підставі».
    pub count: Document,
    /// The norms of the items short, each once.
    pub norms: Vec<NormCalc>,
    /// The position in `norms` of each goods row (`None` if the item has no norm: the whole row is beyond the
    /// norms).
    pub rows: Vec<Option<usize>>,
}

/// The split of one row of the goods: natural loss within the norm and the shortage beyond it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowSplit {
    pub natural: Qty,
    pub beyond: Qty,
}

/// The message of a natural loss written off without a count (Положення № 879, розд. IV п. 4).
pub const NO_COUNT: &str = "Природний убуток списується лише за нестачею, виявленою інвентаризацією (Положення № 879 розд. IV п. 4): введіть списання на підставі інвентаризації";

/// The count a write-off is entered «на підставі» (`None` for another base document or none).
pub fn base_count(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Document>> {
    let Some(base) = doc.based_on else {
        return Ok(None);
    };
    Ok(ctx
        .document_opt(&base)?
        .filter(|d| d.doc_type == InventoryCount::CODE))
}

/// The earlier counts of the same warehouse, not deleted, the latest first.
struct EarlierCounts(Vec<Document>);

impl EarlierCounts {
    fn read(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        count: &Document,
        warehouse: Ref<module_sdk_ledger::kinds::Warehouse>,
    ) -> Result<Self> {
        // Finds the counts of the warehouse through the index of references.
        let mut found: Vec<Document> = ctx
            .documents_naming(
                &count.org,
                warehouse.into(),
                InventoryCount::CODE,
                InventoryCountHeader::F.warehouse.name(),
            )?
            .into_iter()
            .filter(|d| d.id != count.id && !d.deletion_mark && d.moment() < count.moment())
            .collect();
        found.sort_by_key(|d| std::cmp::Reverse(d.moment()));
        Ok(EarlierCounts(found))
    }

    /// The date of the latest of them that counted `item`: the count adjacent to this one for the
    /// item (наказ № 88, дод. 4 п. 4, 8). A row without the actual quantity is not counted yet.
    fn previous_of(&self, item: Ref<Item>) -> Result<Option<Date>> {
        for count in &self.0 {
            let rows = count.table_draft(InventoryCountTables::F.goods).strict()?;
            if rows
                .iter()
                .any(|r| r.item == Some(item) && r.actual_qty.is_some())
            {
                return Ok(Some(count.date));
            }
        }
        Ok(None)
    }
}

/// Whether a document that moves `stock` is an operation of receipt or issue of the warehouse: not
/// a transfer between warehouses, not a surplus of a count and not a write-off of a loss.
fn is_issue(doc: &Document) -> Result<bool> {
    if doc.doc_type == StockTransfer::CODE || doc.doc_type == StockSurplus::CODE {
        return Ok(false);
    }
    if doc.doc_type == StockWriteoff::CODE {
        let reason = doc.header.read(StockWriteoffHeader::F.reason)?;
        return Ok(!WriteoffReason::is_loss(reason));
    }
    Ok(true)
}

/// Whether the item is subject to natural loss: piece and packaged goods are not (наказ № 88,
/// дод. 4 п. 3: goods received and issued without weighing).
fn weighed(ctx: &dyn module_sdk_ledger::BoundedReads, item: &Id) -> Result<bool> {
    let Some(it) = ctx.catalog_item_opt(item)? else {
        return Ok(false);
    };
    Ok(it.data.read(ItemData::F.packaged)? != Some(true))
}

/// The norm of an item among the norms of the calculation.
fn item_norm(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    norms: &[LossNorm],
    item: &Id,
) -> Result<Option<usize>> {
    if !weighed(ctx, item)? {
        return Ok(None);
    }
    Ok(norm_of_item(ctx, norms, item)?.and_then(|n| norms.iter().position(|x| x.id == n.id)))
}

/// Calculates the natural loss of a write-off (`None` if it is not entered «на підставі» a count:
/// the checks reject natural loss then).
pub fn calculate(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    warehouse: Ref<module_sdk_ledger::kinds::Warehouse>,
    rows: &[(Ref<Item>, Qty)],
) -> Result<Option<Calc>> {
    let Some(count) = base_count(ctx, doc)? else {
        return Ok(None);
    };
    let norms = norms_in_effect(ctx, warehouse, count.date)?;
    let (mut calcs, row_norms) = items_short(ctx, &count, warehouse, &norms, rows)?;
    if calcs.is_empty() {
        return Ok(Some(Calc {
            count,
            norms: calcs,
            rows: row_norms,
        }));
    }

    add_issued(ctx, doc, warehouse, count.date, &mut calcs)?;
    for calc in &mut calcs {
        // `fraction` is the percent / 100 (наказ № 88: the norm is a percentage of the issued)
        calc.allowed = calc
            .issued
            .mul_dec(calc.norm.percent.fraction())
            .max_of(Qty::ZERO);
    }
    // Grain and petroleum products: the formulas of their acts over the daily flows.
    kinds::apply(ctx, doc, &count, warehouse, &mut calcs)?;

    add_used_elsewhere(ctx, doc, &count, &mut calcs)?;
    for calc in &mut calcs {
        calc.applied = (calc.allowed - calc.used_elsewhere)
            .min_of(calc.shortage)
            .max_of(Qty::ZERO);
    }
    Ok(Some(Calc {
        count,
        norms: calcs,
        rows: row_norms,
    }))
}

/// The norms of the items of the goods rows, each item once with its shortage, and the position of
/// the norm of each row (`None` for an item without a norm).
fn items_short(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    count: &Document,
    warehouse: Ref<module_sdk_ledger::kinds::Warehouse>,
    norms: &[LossNorm],
    rows: &[(Ref<Item>, Qty)],
) -> Result<(Vec<NormCalc>, Vec<Option<usize>>)> {
    let mut calcs: Vec<NormCalc> = Vec::new();
    let mut row_norms = Vec::with_capacity(rows.len());
    let mut known: BTreeMap<Ref<Item>, Option<usize>> = BTreeMap::new();
    let mut earlier: Option<EarlierCounts> = None;
    for (item, qty) in rows {
        let position = match known.entry(*item) {
            Entry::Occupied(e) => *e.get(),
            Entry::Vacant(e) => {
                let norm = item_norm(ctx, norms, &item.id())?.and_then(|p| norms.get(p));
                *e.insert(match norm {
                    Some(norm) => {
                        let counts = match &mut earlier {
                            Some(c) => c,
                            none => none.insert(EarlierCounts::read(ctx, count, warehouse)?),
                        };
                        calcs.push(NormCalc::of(norm, *item, counts.previous_of(*item)?));
                        calcs.len().checked_sub(1)
                    }
                    None => None,
                })
            }
        };
        if let Some(calc) = position.and_then(|p| calcs.get_mut(p)) {
            calc.shortage += *qty;
        }
        row_norms.push(position);
    }
    Ok((calcs, row_norms))
}

/// The warehouse norms whose act is in force on the date of the count: a percentage of the issued
/// quantity (наказ № 88), grain (наказ № 316) and petroleum products (постанова КМУ № 686).
fn norms_in_effect(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    warehouse: Ref<module_sdk_ledger::kinds::Warehouse>,
    on: Date,
) -> Result<Vec<LossNorm>> {
    let mut norms = Vec::new();
    for base in [
        LossBase::WarehouseIssued,
        LossBase::Grain316,
        LossBase::Petroleum686,
    ] {
        if kinds::act_in_force(ctx, base, on)? {
            let of_base = natural_loss_norm::in_effect(ctx, on, base, Some(warehouse.id()))?;
            norms.extend(of_base);
        }
    }
    Ok(norms)
}

/// Adds the quantity of each item issued from the warehouse after its previous count through this
/// one (наказ № 88, дод. 4 п. 4). For the norms of наказ № 88, the turnover up to a day the item had
/// no book balance is left out: «У тому випадку, якщо в період між двома суміжними інвентаризаціями
/// на будь-яку дату книжних залишків … товару на складі не було, весь оборот по цьому товару за
/// дні, що передують цій даті, при нарахуванні природного убутку в розрахунок не береться» (дод. 4
/// п. 6 абз. 2). The balance of a day is the one at its end.
fn add_issued(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    warehouse: Ref<module_sdk_ledger::kinds::Warehouse>,
    count: Date,
    calcs: &mut [NormCalc],
) -> Result<()> {
    let Some(from) = calcs.iter().map(NormCalc::from).min() else {
        return Ok(());
    };
    // The balances before the earliest period; the movements bring them to each day.
    let opening = book_balances(ctx, &doc.org, warehouse, Moment::start_of(from))?;
    let mut balances: Vec<Qty> = calcs
        .iter()
        .map(|c| opening.get(&c.item).into_iter().map(|(qty, _)| *qty).sum())
        .collect();
    let mut moves = ctx.movements_of_period(
        StockRecord::CODE,
        &doc.org,
        from,
        count,
        &DimFilter::new().dim(StockRecord::F.warehouse, &warehouse),
    )?;
    moves.sort_by_key(|m| m.moment);

    let of_item: BTreeMap<Ref<Item>, usize> = calcs
        .iter()
        .enumerate()
        .map(|(position, c)| (c.item, position))
        .collect();
    let mut issues: BTreeMap<Id, bool> = BTreeMap::new();
    for day in moves.chunk_by(|a, b| a.moment.date == b.moment.date) {
        for m in day.iter().filter(|m| m.recorder_id != doc.id) {
            let record = StockRecord::from_reg_row(&m.row)?;
            let Some(&position) = record.item.as_ref().and_then(|i| of_item.get(i)) else {
                continue;
            };
            let (Some(calc), Some(balance)) = (calcs.get_mut(position), balances.get_mut(position))
            else {
                continue;
            };
            let qty = record.qty.abs();
            if m.sign >= 0 {
                *balance += qty;
                continue;
            }
            *balance -= qty;
            if m.moment.date < calc.from() {
                continue;
            }
            let issue = match issues.entry(m.recorder_id) {
                Entry::Occupied(known) => *known.get(),
                Entry::Vacant(new) => *new.insert(match ctx.document_opt(&m.recorder_id)? {
                    Some(d) => is_issue(&d)?,
                    None => true,
                }),
            };
            if issue {
                calc.issued += qty;
            }
        }
        // The day of the count itself is judged by the count.
        if day.first().is_some_and(|m| m.moment.date < count) {
            for (calc, balance) in calcs.iter_mut().zip(&balances) {
                if calc.norm.base == LossBase::WarehouseIssued && !balance.is_positive() {
                    calc.issued = Qty::ZERO;
                }
            }
        }
    }
    Ok(())
}

/// Adds what the other write-offs of the same count have taken of the norms of the items: there is
/// one norm of the count for all of them.
fn add_used_elsewhere(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    count: &Document,
    calcs: &mut [NormCalc],
) -> Result<()> {
    for other in other_writeoffs(ctx, doc, count)? {
        let lines = other
            .table_draft(StockWriteoffTables::F.natural_loss)
            .strict()?;
        for line in lines {
            let (Some(norm), Some(applied)) = (line.norm, line.applied) else {
                continue;
            };
            match line.item {
                Some(item) => {
                    if let Some(calc) = calcs
                        .iter_mut()
                        .find(|c| c.norm.id == norm.id() && c.item == item)
                    {
                        calc.used_elsewhere += applied;
                    }
                }
                // A write-off of an earlier version keeps one line for the group of the norm: its
                // rows took the norm in their order (`Calc::split`).
                None => {
                    let mut left = applied;
                    for (item, qty) in goods_rows(&other)? {
                        let Some(calc) = calcs
                            .iter_mut()
                            .find(|c| c.norm.id == norm.id() && c.item == item)
                        else {
                            continue;
                        };
                        let took = qty.min_of(left).max_of(Qty::ZERO);
                        calc.used_elsewhere += took;
                        left -= took;
                    }
                }
            }
        }
    }
    Ok(())
}

/// The other posted write-offs of natural loss entered «на підставі» the same count.
fn other_writeoffs(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    count: &Document,
) -> Result<Vec<Document>> {
    // The documents entered on the basis of the count.
    ctx.documents_based_on(&count.id)?
        .into_iter()
        .filter(|d| {
            d.doc_type == StockWriteoff::CODE
                && d.status == DocStatus::Posted
                && d.date >= count.date
        })
        .filter(|d| d.id != doc.id && !d.deletion_mark && d.based_on == Some(count.id))
        .filter_map(|d| match d.header.read(StockWriteoffHeader::F.reason) {
            Ok(Some(WriteoffReason::NaturalLoss)) => Some(Ok(d)),
            Ok(
                Some(
                    WriteoffReason::Shortage
                    | WriteoffReason::Spoilage
                    | WriteoffReason::Admin
                    | WriteoffReason::Selling
                    | WriteoffReason::Production
                    | WriteoffReason::Overhead
                    | WriteoffReason::MartialDestruction
                    | WriteoffReason::DefenseTransfer
                    | WriteoffReason::WarrantyRepair
                    | WriteoffReason::Capital,
                )
                | None,
            ) => None,
            Err(e) => Some(Err(e)),
        })
        .collect::<Result<Vec<_>>>()
}

impl Calc {
    /// Splits the rows in their order: each row with a norm takes what is left of the norm; the
    /// rest of that row, and every row without a norm, is beyond the norms.
    pub fn split(&self, rows: &[(Ref<Item>, Qty)]) -> Vec<RowSplit> {
        let mut left: Vec<Qty> = self.norms.iter().map(|c| c.applied).collect();
        rows.iter()
            .zip(&self.rows)
            .map(|((_, qty), pos)| {
                let natural = match pos.and_then(|p| left.get_mut(p)) {
                    Some(l) => {
                        let n = (*qty).min_of(*l).max_of(Qty::ZERO);
                        *l -= n;
                        n
                    }
                    None => Qty::ZERO,
                };
                RowSplit {
                    natural,
                    beyond: *qty - natural,
                }
            })
            .collect()
    }

    /// The rows of the table «Розрахунок природного убутку».
    pub fn lines(&self) -> Vec<NaturalLossLine> {
        self.norms
            .iter()
            .filter(|c| !c.issued.is_zero() || !c.shortage.is_zero())
            .map(|c| NaturalLossLine {
                norm: Some(Ref::new(c.norm.id)),
                item: Some(c.item),
                issued: Some(c.issued),
                receipt_qty: c.figures.receipt,
                base_qty: c.figures.base,
                batch_storage_days: c.figures.storage_days,
                storage_qty_days: c.figures.storage_qty_days,
                percent: match c.norm.base {
                    LossBase::Grain316 => c.figures.percent,
                    LossBase::Petroleum686 => None,
                    LossBase::RetailTurnover | LossBase::WarehouseIssued => Some(c.norm.percent),
                },
                allowed: Some(c.allowed),
                shortage: Some(c.shortage),
                used_elsewhere: Some(c.used_elsewhere),
                applied: Some(c.applied),
            })
            .collect()
    }
}

/// The goods rows of a draft (`item`, `qty`), the rows without them skipped.
pub fn goods_rows(doc: &Document) -> Result<Vec<(Ref<Item>, Qty)>> {
    let rows = doc.table_draft(StockWriteoffTables::F.goods).strict()?;
    Ok(rows
        .into_iter()
        .filter_map(|r| Some((r.item?, r.qty?)))
        .collect())
}

/// Fills the table «Розрахунок природного убутку» of a write-off: computed for the
/// reason «Природний убуток у межах норм», cleared for another reason.
pub fn fill_table(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &mut Document) -> Result<()> {
    let table = StockWriteoffTables::F.natural_loss;
    let h = StockWriteoffHeader::F;
    // For an unknown reason or warehouse the save is rejected, so the table stays blank.
    let lines = if let (Ok(Some(WriteoffReason::NaturalLoss)), Ok(Some(wh))) =
        (doc.header.read(h.reason), doc.header.read(h.warehouse))
    {
        let rows = goods_rows(doc)?;
        calculate(ctx, doc, wh, &rows)?.map(|c| c.lines())
    } else {
        None
    };
    doc.rows_mut(table.name()).clear();
    if let Some(lines) = lines {
        doc.set_table(table, &lines);
    }
    Ok(())
}

/// Warnings for the rows whose item has no norm on the date of the count: the whole row is a
/// shortage beyond the norms (ПЗ з ПДВ and 072).
pub fn no_norm_warnings(
    ctx: &dyn module_sdk_ledger::PostingReads,
    doc: &Document,
) -> Result<Vec<Notice>> {
    let h = StockWriteoffHeader::F;
    let Some(wh) = doc.header.read(h.warehouse)? else {
        return Ok(Vec::new());
    };
    let rows = goods_rows(doc)?;
    let Some(calc) = calculate(ctx, doc, wh, &rows)? else {
        return Ok(Vec::new());
    };
    let goods = StockWriteoffTables::F.goods;
    let item = super::model::WriteoffLine::F.item;
    let mut out = Vec::new();
    for (i, ((it, _), pos)) in rows.iter().zip(&calc.rows).enumerate() {
        if let Some(note) = pos
            .and_then(|p| calc.norms.get(p))
            .and_then(|c| c.figures.note.as_ref())
        {
            out.push(
                Notice::new(InventoryNotice::NaturalLossNoNorm, note.clone()).at(format!(
                    "{}[{i}].{}",
                    goods.name(),
                    item.name()
                )),
            );
            continue;
        }
        if pos.is_some() || !weighed(ctx, &it.id())? {
            continue;
        }
        out.push(
            Notice::new(
                InventoryNotice::NaturalLossNoNorm,
                format!(
                    "Для товару «{}» на складі «{}» на {} норми природного убутку немає: за Положенням № 879 розд. IV п. 4 втрата — нестача понад норму (ПЗ з ПДВ і рахунок 072)",
                    ctx.repr(&it.id().to_string())?,
                    ctx.repr(&wh.id().to_string())?,
                    calc.count.date.format("%d.%m.%Y")
                ),
            )
            .at(format!("{}[{i}].{}", goods.name(), item.name())),
        );
    }
    Ok(out)
}
