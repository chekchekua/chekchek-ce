//! What the returns of goods given or received free of charge share: how much of the base document
//! has not been returned yet, and the check of the rows against it.

use std::collections::BTreeMap;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, FieldId, FieldSet, TableId, Taken};

use super::common::{GoodsRow, path, row_msg};

/// The quantity of a goods row (`item`, `qty`) as the rows of the base and of its returns name it.
const ITEM: &str = "item";
const QTY: &str = "qty";
const GOODS: &str = "goods";

/// The quantity of `rows` by item.
fn by_item(rows: &[Row]) -> Result<BTreeMap<Id, Qty>> {
    let mut out = BTreeMap::new();
    for row in rows {
        if let Some(item) = row.get_id(ITEM)? {
            *out.entry(item).or_insert(Qty::ZERO) += row.get_qty(QTY)?;
        }
    }
    Ok(out)
}

/// What the returns `took` (documents of the type `code`) left of the goods of `base`, by item.
pub(crate) fn left(base: &Document, took: &[Document], code: &str) -> Result<BTreeMap<Id, Qty>> {
    let mut left = by_item(base.rows(GOODS))?;
    for d in took.iter().filter(|d| d.doc_type == code) {
        for (item, qty) in by_item(d.rows(GOODS))? {
            if let Some(rest) = left.get_mut(&item) {
                *rest -= qty;
            }
        }
    }
    Ok(left)
}

/// The rows «на підставі» of a return: the goods of the base with what is left of them, a row per
/// item in the order of the base.
pub(crate) fn rows_left(base: &Document, left: &BTreeMap<Id, Qty>) -> Result<Vec<Row>> {
    let mut left = left.clone();
    let mut rows = Vec::new();
    for source in base.rows(GOODS) {
        let Some(item) = source.get_id(ITEM)? else {
            continue;
        };
        let Some(qty) = left.remove(&item).filter(|q| q.is_positive()) else {
            continue;
        };
        let mut row = Row::new();
        row.put(ITEM, item);
        row.put(QTY, qty);
        rows.push(row);
    }
    Ok(rows)
}

/// Whether the base document was drawn up in an earlier year than the return: the expense or the
/// income it booked is in the filed statements of that year.
pub(crate) fn of_past_year(base: &Document, doc: &Document) -> bool {
    use chrono::Datelike;
    base.date.year() < doc.date.year()
}

/// The words of a check of the rows: how the base is called in its messages.
pub(crate) struct BaseWords {
    /// «за передачею», «за отриманням».
    pub by: &'static str,
    /// «передано», «отримано».
    pub moved: &'static str,
}

/// The rows of a return take no more of an item than its base has left, all rows together.
pub(crate) fn check_left<R: FieldSet>(
    ctx: &dyn PostingReads,
    (doc, base): (&Document, &Document),
    table: TableId<R, impl Sized>,
    qty: FieldId<Qty, R>,
    rows: &[GoodsRow],
    words: &BaseWords,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let taken = Taken::of(ctx, AnyDocRef(base.id), &doc.id)?;
    let mut left = left(base, taken.docs()?, &doc.doc_type)?;
    for (i, row) in rows.iter().enumerate() {
        // A row without an item or a quantity is refused by the check of the rows.
        let (Some(item), Some(qty_back)) = (row.item, row.qty) else {
            continue;
        };
        let name = || ctx.repr(&item.id().to_string());
        match left.get_mut(&item.id()) {
            None => errors.push(FieldError::new(
                path(table, i, qty),
                row_msg(
                    i,
                    &format!(
                        "«{}» документом «{}» не {}",
                        name()?,
                        ctx.repr(&base.id.to_string())?,
                        words.moved
                    ),
                ),
            )),
            Some(rest) => {
                if qty_back > *rest {
                    errors.push(FieldError::new(
                        path(table, i, qty),
                        row_msg(
                            i,
                            &format!(
                                "«{}»: більше, ніж лишилося повернути {} ({})",
                                name()?,
                                words.by,
                                module_sdk_ledger::kernel::format_qty_ua(*rest)
                            ),
                        ),
                    ));
                }
                *rest -= qty_back;
            }
        }
    }
    Ok(())
}
