//! The natural loss of a write-off (наказ Мінторгу СРСР від 02.04.1987 № 88 та Інструкція до
//! нього): the group norms on the turnover between two counts, what other write-offs of the same
//! count already took, and the form command `retail.writeoff.fillNaturalLoss`, which splits the
//! shortage rows at the norm boundary.

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::ports::natural_loss::norm_of_item;
use module_sdk_ledger::ports::{LossBase, LossNorm, NaturalLossNorms};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{CapRef, FieldSet, Ref, RegisterRecord, TypedRow};

use super::{
    LossKind, NaturalLossLine, OffLine, RETAIL_WRITEOFF, WriteoffHeader, WriteoffLine,
    WriteoffTables, off_lines,
};
use crate::documents::common::{item_info, store_field_name, store_of};
use crate::documents::fields::StoreField;
use crate::documents::retail_inventory::{InventoryHeader, count_rows, previous_inventory};
use crate::model::catalogs::{RetailStore, Store};
use crate::model::policy::RetailPolicy;
use crate::registers::RetailSalesRecord;

/// One norm of the natural loss calculation.
#[derive(Debug, Clone, PartialEq)]
pub struct NormCalc {
    pub norm: LossNorm,
    /// The group's retail turnover at sale prices between the counts, under п. 9 of the Instruction
    /// to наказ № 88: the actual balance at the start + the receipts − the issues of п. 8 − the
    /// actual balance at the end ([`natural_loss`]).
    pub turnover: Amount,
    pub allowed: Amount,
    /// Shortage of the group in the document (sale value).
    pub shortage: Amount,
    /// Natural loss of the group written off by the other posted write-offs of the same count.
    pub used_elsewhere: Amount,
    /// `min(allowed − used_elsewhere, shortage)`, not below zero.
    pub applied: Amount,
}

/// The period of the turnover: after the previous count up to the count of the write-off.
fn turnover_period(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    inventory: &Document,
    store: Ref<RetailStore>,
) -> Result<(Option<Date>, Date)> {
    let previous = InventoryHeader::read_draft(&inventory.header)
        .strict()?
        .previous_inventory;
    let prev = match previous {
        Some(p) => ctx.document_opt(&p.id())?,
        None => previous_inventory(ctx, inventory, store)?,
    };
    Ok((prev.map(|p| p.date), inventory.date))
}

/// A line's norm: that of its item's group; for a store without item accounting, the row's norm, or
/// the only norm with a turnover.
pub(super) fn line_norm(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    norms: &[NormCalc],
    line: &OffLine,
) -> Result<Option<usize>> {
    if let Some(n) = line.norm {
        return Ok(norms.iter().position(|c| c.norm.id == n.id()));
    }
    if let Some(item) = line.item {
        // п. 7 Інструкції № 88: piece and packaged goods are not subject to natural loss
        if item_info(ctx, item)?.packaged {
            return Ok(None);
        }
        let list: Vec<LossNorm> = norms.iter().map(|c| c.norm.clone()).collect();
        return Ok(norm_of_item(ctx, &list, &item.id())?
            .and_then(|n| norms.iter().position(|c| c.norm.id == n.id)));
    }
    let with_turnover: Vec<usize> = (0..norms.len())
        .filter(|&i| norms[i].turnover.is_positive())
        .collect();
    Ok(match with_turnover.as_slice() {
        [only] => Some(*only),
        _ => None,
    })
}

/// The norm of an item's group (its index in `calcs`), cached: none for piece and packaged goods
/// (п. 7 Інструкції № 88) and for an item in no group that has a norm.
fn group_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    calcs: &[NormCalc],
    list: &[LossNorm],
    cache: &mut BTreeMap<Ref<Item>, Option<usize>>,
    item: Ref<Item>,
) -> Result<Option<usize>> {
    if let Some(p) = cache.get(&item) {
        return Ok(*p);
    }
    // п. 7: piece and packaged goods are not subject to natural loss
    let packaged = item_info(ctx, item)?.packaged;
    let p = if packaged {
        None
    } else {
        norm_of_item(ctx, list, &item.id())?
            .and_then(|n| calcs.iter().position(|c| c.norm.id == n.id))
    };
    cache.insert(item, p);
    Ok(p)
}

/// Whether a `retail.sales` return (its attributes include `saleDate`, the sale day of a return of
/// goods sold on an earlier day) returns goods sold on or before `count`, the day of the previous
/// count (a provisional decision); false for a return without the day of its sale (a same-day one)
/// or without a previous count.
fn sold_before(attrs: Option<&serde_json::Value>, count: Option<Date>) -> Result<bool> {
    let (Some(count), Some(day)) = (
        count,
        attrs
            .and_then(|a| a.get("saleDate"))
            .and_then(serde_json::Value::as_str),
    ) else {
        return Ok(false);
    };
    // The Z-report writes the day of the sale (`ReturnAttrs`); another text is a broken movement.
    let day = day
        .parse::<Date>()
        .map_err(|e| Error::internal(format!("дата продажу повернення «{day}»: {e}")))?;
    Ok(day <= count)
}

/// The natural loss calculation of a write-off (`None` without an inventory count).
pub fn natural_loss(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    store: &Store,
    lines: &[OffLine],
) -> Result<Option<Vec<NormCalc>>> {
    let Some(inv) = WriteoffHeader::read_draft(&doc.header).strict()?.inventory else {
        return Ok(None);
    };
    let Some(count) = ctx.document_opt(&inv.id())? else {
        return Ok(None);
    };
    let (from, to) = turnover_period(ctx, &count, store.id)?;
    // Reads the shop's «% до товарообороту» norms from the catalog of «Склад» (through the port); a
    // card for the shop's warehouse takes priority over a card for every warehouse.
    let norms = ctx.service::<dyn NaturalLossNorms>()?.in_effect(
        ctx,
        to,
        LossBase::RetailTurnover,
        Some(store.warehouse.id()),
    )?;
    if norms.is_empty() {
        return Ok(Some(Vec::new()));
    }

    let mut turnover = Turnover::new(ctx, store, norms);
    turnover.add_sales(&doc.org, from, to)?;
    turnover.add_count_differences(&count)?;
    let mut calcs = turnover.calcs;
    for calc in &mut calcs {
        // The allowed loss: round2(turnover × percent / 100) (наказ № 88, Інструкція п. 5).
        calc.allowed = calc
            .turnover
            .percent(calc.norm.percent, Rounding::Kopeck)
            .max_of(Amount::ZERO);
    }
    for line in lines.iter().filter(|line| line.kind.is_shortage()) {
        if let Some(norm) = line_norm(ctx, &calcs, line)? {
            calcs[norm].shortage += line.sale;
        }
    }
    add_other_writeoffs(ctx, doc, &count, store, &mut calcs)?;
    for calc in &mut calcs {
        calc.applied = (calc.allowed - calc.used_elsewhere)
            .min_of(calc.shortage)
            .max_of(Amount::ZERO);
    }
    Ok(Some(calcs))
}

/// The turnover of a store between two counts by the groups of the norms.
///
/// The base of the norm is the retail turnover of п. 9 of the Instruction (додаток № 2 до наказу №
/// 88): «До суми природного убутку на фактичні залишки товарів за даними інвентаризації на початок
/// звітного періоду додається сума обчисленого убутку за документами на товари, що надійшли за цей
/// же період, і віднімається убуток, обчислений за документами на товари, перелічені у п. 8 цієї
/// Інструкції, а також на фактичний залишок товарів за інвентарним описом на кінець звітного
/// періоду»: the balance at the start + the receipts − the issues of п. 8 (to other shops, back to
/// suppliers, written off by acts: not sales) − the actual balance at the end. The book balance at
/// the end is the start + the receipts − the issues of п. 8 − the sales, so the turnover is the
/// sales plus the count's shortage less its surplus: sales of 800,00 and a shortage of 20,00 give
/// 820,00, not 800,00. Price changes between the counts are not included: the norm applies to the
/// retail turnover (п. 2) of goods sold (п. 6), and a revaluation is neither.
struct Turnover<'a> {
    ctx: &'a dyn module_sdk_ledger::BoundedReads,
    store: &'a Store,
    calcs: Vec<NormCalc>,
    list: Vec<LossNorm>,
    groups: BTreeMap<Ref<Item>, Option<usize>>,
}

impl<'a> Turnover<'a> {
    fn new(
        ctx: &'a dyn module_sdk_ledger::BoundedReads,
        store: &'a Store,
        list: Vec<LossNorm>,
    ) -> Self {
        let calcs = list
            .iter()
            .map(|norm| NormCalc {
                norm: norm.clone(),
                turnover: Amount::ZERO,
                allowed: Amount::ZERO,
                shortage: Amount::ZERO,
                used_elsewhere: Amount::ZERO,
                applied: Amount::ZERO,
            })
            .collect();
        Turnover {
            ctx,
            store,
            calcs,
            list,
            groups: BTreeMap::new(),
        }
    }

    fn norm_of(&mut self, item: Ref<Item>) -> Result<Option<usize>> {
        group_of(self.ctx, &self.calcs, &self.list, &mut self.groups, item)
    }

    /// The sales of the store after the previous count (`from`) through the day of this one.
    fn add_sales(&mut self, org: &Id, from: Option<Date>, to: Date) -> Result<()> {
        let sales = self.ctx.movements_of_period(
            RetailSalesRecord::CODE,
            org,
            // saturate: without a previous count, the sales are taken from the open start
            from.map_or(
                module_sdk_ledger::kernel::dates::OPEN_START,
                module_sdk_ledger::kernel::dates::next_day,
            ),
            to,
            &DimFilter::new().dim(RetailSalesRecord::F.warehouse, &self.store.warehouse),
        )?;
        for movement in sales {
            let sale = RetailSalesRecord::from_reg_row(&movement.row)?;
            let Some(item) = sale.item else {
                continue;
            };
            let is_return = movement.sign < 0;
            // A provisional decision: a return of goods sold on or before the day of the previous
            // count is a receipt of the period, «товари, що надійшли за цей же період» of п. 9, not
            // a decrease of its sales (п. 6: the norms apply «лише до товарів, проданих за звітний
            // період»; the returns are not among the issues of п. 8). A return of goods sold after
            // that count lowers the period's sales (two readings of п. 9, unverified).
            if is_return && sold_before(movement.attrs.as_ref(), from)? {
                continue;
            }
            if let Some(norm) = self.norm_of(item)? {
                self.calcs[norm].turnover += if is_return { -sale.gross } else { sale.gross };
            }
        }
        Ok(())
    }

    /// The shortage of the count less its surplus. A count row without an item (a shop without item
    /// accounting) goes to the only norm with a turnover, like a write-off row ([`line_norm`]).
    fn add_count_differences(&mut self, count: &Document) -> Result<()> {
        let with_sales: Vec<usize> = (0..self.calcs.len())
            .filter(|&i| self.calcs[i].turnover.is_positive())
            .collect();
        for row in count_rows(self.ctx, count, self.store)? {
            let norm = match row.item {
                Some(item) => self.norm_of(item)?,
                None => match with_sales.as_slice() {
                    [only] => Some(*only),
                    _ => None,
                },
            };
            if let Some(norm) = norm {
                // `diff_sale` is `actual − book`, so a shortage adds to the turnover and a surplus
                // subtracts from it.
                self.calcs[norm].turnover -= row.diff_sale;
            }
        }
        Ok(())
    }
}

/// What the other posted write-offs of the count took: they share its norm (п. 5, 6 Інструкції №
/// 88).
fn add_other_writeoffs(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    count: &Document,
    store: &Store,
    calcs: &mut [NormCalc],
) -> Result<()> {
    let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
    for other in ctx.documents_referring(
        &count.id,
        RETAIL_WRITEOFF,
        WriteoffHeader::F.inventory.name(),
    )? {
        if other.id == doc.id || other.status != DocStatus::Posted {
            continue;
        }
        for line in off_lines(ctx, &other, store, &policy)? {
            if line.kind != LossKind::NaturalLoss {
                continue;
            }
            if let Some(norm) = line_norm(ctx, calcs, &line)? {
                calcs[norm].used_elsewhere += line.sale;
            }
        }
    }
    Ok(())
}

/// Splits the shortage rows of a write-off into natural loss, up to the applied amount of each
/// norm, and the rest, splitting the boundary row (`retail.writeoff.fillNaturalLoss`). Natural loss
/// rows beyond the norm become «винних не встановлено» unless they name a culpable person.
pub fn apply_natural_loss(ctx: &dyn PostingReads, doc: &mut Document) -> Result<()> {
    let store = counted_store(ctx, doc)?;
    let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
    let goods = WriteoffTables::F.goods.name();
    let kind = WriteoffLine::F.kind;
    // Natural loss rows are first turned back into plain shortage rows, then re-split.
    for row in doc.rows_mut(goods) {
        if row.read(kind)? == Some(LossKind::NaturalLoss) {
            row.write(kind, LossKind::Unknown);
        }
    }
    let lines = off_lines(ctx, doc, &store, &policy)?;
    let Some(calcs) = natural_loss(ctx, doc, &store, &lines)? else {
        return Ok(());
    };

    let mut remaining: Vec<Amount> = calcs.iter().map(|calc| calc.applied).collect();
    let by_row: BTreeMap<usize, &OffLine> = lines.iter().map(|line| (line.row, line)).collect();
    let mut rows: Vec<Row> = Vec::new();
    for (i, row) in doc.rows(goods).iter().enumerate() {
        let line = by_row.get(&i).filter(|line| line.kind.is_shortage());
        let norm = match line {
            Some(line) => line_norm(ctx, &calcs, line)?,
            None => None,
        };
        match (line, norm) {
            (Some(line), Some(norm)) => rows.extend(split_row(
                row,
                line,
                store.item_accounting,
                calcs[norm].norm.id,
                &mut remaining[norm],
            )),
            _ => rows.push(row.clone()),
        }
    }
    *doc.rows_mut(goods) = rows;
    fill_calc_table(doc, &calcs);
    Ok(())
}

/// The store of a write-off that a count supports.
fn counted_store(ctx: &dyn PostingReads, doc: &Document) -> Result<Store> {
    let header = WriteoffHeader::read_draft(&doc.header).strict()?;
    let store = header.store.store.ok_or_else(|| {
        Error::field(
            store_field_name(),
            format!("Не заповнено поле «{}»", StoreField::F.store.label()),
        )
    })?;
    let store = store_of(ctx, doc, store)?;
    store.require_sale_prices(store_field_name())?;
    if header.inventory.is_none() {
        return Err(Error::field(
            WriteoffHeader::F.inventory.name(),
            "Природний убуток списується лише за результатами інвентаризації (п. 5 Інструкції № 88): вкажіть інвентаризацію",
        ));
    }
    Ok(store)
}

/// A shortage row as natural loss while its norm has something `left`, and the rest of it.
fn split_row(row: &Row, line: &OffLine, itemised: bool, norm: Id, left: &mut Amount) -> Vec<Row> {
    if !left.is_positive() || !line.sale.is_positive() {
        return vec![row.clone()];
    }
    let f = WriteoffLine::F;
    let mut natural = row.clone();
    natural.write(f.kind, LossKind::NaturalLoss);
    // The key order of the row is kept (`TypedRow::unset` would move the last key).
    natural.shift_remove(f.culpable_person.name());
    natural.shift_remove(f.recovery_amount.name());
    natural.write(f.norm, CapRef::new(norm));
    if line.sale <= *left {
        *left -= line.sale;
        return vec![natural];
    }

    // The boundary row is split: the natural loss part never exceeds what is left of the norm.
    let mut rest = row.clone();
    if !itemised {
        natural.write(f.sale, *left);
        rest.write(f.sale, line.sale - *left);
        *left = Amount::ZERO;
        return vec![natural, rest];
    }
    let Some(fitting) = fitting(line, *left) else {
        return vec![row.clone()];
    };
    rest.write(f.qty, line.qty - fitting.qty);
    if !fitting.qty.is_positive() {
        return vec![rest];
    }
    natural.write(f.qty, fitting.qty);
    *left -= fitting.value;
    vec![natural, rest]
}

/// The part of a row that fits into a norm.
struct Fitting {
    qty: Qty,
    value: Amount,
}

/// The largest quantity of a row (3 decimals) whose sale value is within `left`; `None` for a row
/// without a quantity, which is not split.
fn fitting(line: &OffLine, left: Amount) -> Option<Fitting> {
    // The unit sale value, unrounded.
    let unit = line.sale.exact().checked_div(Exact::from(line.qty))?;
    let value_of = |qty: Qty| (Exact::from(qty) * unit).round(Rounding::Kopeck);
    let fits = left
        .exact()
        .checked_div(unit)
        // saturate: a unit of zero value (rejected earlier) fits no quantity
        .unwrap_or(Exact::ZERO)
        .min_of(Exact::from(line.qty));
    let mut qty = Qty::new(fits.decimal().trunc_with_scale(3));
    while qty.is_positive() && value_of(qty) > left {
        qty -= Qty::from_scaled(1);
    }
    Some(Fitting {
        qty,
        value: value_of(qty),
    })
}

/// The table «Розрахунок природного убутку» of a write-off from a calculation.
pub(super) fn fill_calc_table(doc: &mut Document, calcs: &[NormCalc]) {
    let rows: Vec<NaturalLossLine> = calcs
        .iter()
        .filter(|c| !c.turnover.is_zero() || !c.shortage.is_zero())
        .map(|c| NaturalLossLine {
            norm: Some(CapRef::new(c.norm.id)),
            turnover: Some(c.turnover),
            percent: Some(c.norm.percent),
            allowed: Some(c.allowed),
            shortage_of_group: Some(c.shortage),
            used_elsewhere: Some(c.used_elsewhere),
            applied: Some(c.applied),
        })
        .collect();
    // The table is computed, so it is written anew, row by row.
    let table = WriteoffTables::F.natural_loss;
    doc.rows_mut(table.name()).clear();
    doc.set_table(table, &rows);
}
