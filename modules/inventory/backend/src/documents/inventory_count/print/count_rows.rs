//! The lines of an inventory count as its print forms show them («Інвентаризаційний опис»,
//! «Порівняльна відомість результатів інвентаризації») and the materially responsible person of
//! the count.

use module_sdk_ledger::people::{CommissionMember, Signatory};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::count_receipt::{CountReceipt, after_count};
use module_sdk_ledger::typed::FieldSet;

use crate::documents::inventory_count::{
    InventoryCountHeader, InventoryCountTables, responsible_of,
};
use crate::print::common::{ItemText, item_text, warehouse_text};

/// A line of an inventory count as printed: book and counted quantities and values.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CountRow {
    pub item: ItemText,
    pub price: Price,
    pub book_qty: Qty,
    pub book_amount: Amount,
    /// `None` if not counted yet (a blank list for the commission).
    pub actual_qty: Option<Qty>,
    /// `book_amount + price × (actual − book)`: the actual value differs from the book one by
    /// exactly the amount of the shortage or surplus.
    pub actual_amount: Option<Amount>,
    pub diff_qty: Qty,
    pub diff_amount: Amount,
}

/// The lines of an inventory count with the book figures of its last save: the ones the form shows
/// and the commission signs (Положення № 879, розд. II п. 20). A back-dated document does not change
/// a printed sheet: the form warns that the count must be refreshed (`book_changes`).
pub(crate) fn count_rows(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Vec<CountRow>> {
    let mut out = Vec::new();
    for row in doc.table_draft(InventoryCountTables::F.goods).strict()? {
        let item = row.item;
        // A saved row with an item has every book figure.
        let (book_qty, book_amount, price) = row
            .book_qty
            .zip(row.book_amount)
            .zip(row.price)
            .map(|((qty, amount), price)| (qty, amount, price))
            // saturate: a row without an item prints zero book figures
            .unwrap_or_default();
        let actual_qty = row.actual_qty;
        let (diff_qty, diff_amount, actual_amount) = match actual_qty {
            Some(actual) => {
                let diff = actual - book_qty;
                let diff_amount = price * diff;
                (diff, diff_amount, Some(book_amount + diff_amount))
            }
            None => (Qty::ZERO, Amount::ZERO, None),
        };
        out.push(CountRow {
            item: item_text(ctx, item)?,
            price,
            book_qty,
            book_amount,
            actual_qty,
            actual_amount,
            diff_qty,
            diff_amount,
        });
    }
    Ok(out)
}

/// The materially responsible person of a count on its date: the one in the document field, or else
/// the warehouse's person (the name from the person's card, the position on that date).
pub(crate) fn count_responsible(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Option<Signatory>> {
    let h = InventoryCountHeader::read_draft(&doc.header).strict()?;
    if let Some(own) = module_sdk_ledger::people::signatory_of(ctx, h.responsible, doc.date)? {
        return Ok(Some(own));
    }
    Ok(warehouse_text(ctx, h.warehouse, doc.date)?.responsible)
}

/// The receipts after a count: of the person the list prints, the one in the document field or else
/// the warehouse's. The document has no reason of its own, so a change of the person is read from
/// the comment.
pub(crate) fn count_receipts(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Vec<CountReceipt>> {
    let h = InventoryCountHeader::read_draft(&doc.header).strict()?;
    let person = responsible_of(ctx, doc, h.warehouse)?;
    after_count(ctx, person, &doc.comment, doc.date)
}

/// The commission of a count, from its table; if it is empty, the list prints blank spaces.
pub(crate) fn count_commission(doc: &Document) -> Result<Vec<CommissionMember>> {
    doc.table(InventoryCountTables::F.commission)
}
