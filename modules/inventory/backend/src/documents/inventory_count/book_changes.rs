//! What changed in the books after the comparison sheet of a count was drawn up. The rows of the
//! count keep the book figures of its last save: these are the figures of the sheet and of the
//! approved protocol. The results are recorded «на підставі затвердженого протоколу» by the
//! differences of the sheet (Положення № 879, розд. II п. 20, розд. IV п. 1, 3), so when a
//! back-dated document has changed the book quantity since, the results are neither recorded by the
//! old differences (the books would not match the counted stock) nor by new ones (which nobody has
//! approved): the count is refreshed and the sheet is drawn up again.

use std::collections::HashMap;

use module_sdk_ledger::kernel::format_date_ua;
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, TypedRow};

use super::{CountRow, InventoryCount, InventoryCountHeader, InventoryCountTables, REFRESH_COUNT};
use crate::documents::common::stock_moment;
use crate::queries::book_balances::book_balances;
use crate::rules::notices::InventoryNotice;
use module_sdk_ledger::typed::Kind;

/// How many items a message names; the others are counted.
pub(super) const NAMED: usize = 5;

/// An item whose book quantity is no longer the one of the sheet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct BookChange {
    item: Ref<Item>,
    sheet: Qty,
    now: Qty,
}

/// The items of `count` whose book quantity at its moment differs from the one the count keeps (a
/// row without an item or never recalculated is not compared).
pub(super) fn book_changes(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    count: &Document,
) -> Result<Vec<BookChange>> {
    let Some(warehouse) = count.header.read(InventoryCountHeader::F.warehouse)? else {
        return Ok(Vec::new());
    };
    let r = CountRow::F;
    let mut sheet: Vec<(Ref<Item>, Qty)> = Vec::new();
    for row in count.rows(InventoryCountTables::F.goods.name()) {
        if let (Some(item), Some(qty)) = (row.read(r.item)?, row.read(r.book_qty)?) {
            sheet.push((item, qty));
        }
    }
    if sheet.is_empty() {
        return Ok(Vec::new());
    }
    let books: HashMap<Ref<Item>, (Qty, Amount)> =
        book_balances(ctx, &count.org, warehouse, stock_moment(count))?;
    Ok(sheet
        .into_iter()
        .filter_map(|(item, sheet)| {
            let now: Qty = books.get(&item).into_iter().map(|(qty, _)| *qty).sum();
            (now != sheet).then_some(BookChange { item, sheet, now })
        })
        .collect())
}

/// The text about the changed book quantities of `count`; `None` when the sheet still matches the
/// books.
fn changed_text(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    count: &Document,
) -> Result<Option<String>> {
    let changes = book_changes(ctx, count)?;
    if changes.is_empty() {
        return Ok(None);
    }
    let mut named = Vec::new();
    for c in changes.iter().take(NAMED) {
        named.push(format!(
            "{} — у відомості {}, зараз {}",
            ctx.repr(&c.item.id().to_string())?,
            module_sdk_ledger::format::qty(c.sheet),
            module_sdk_ledger::format::qty(c.now)
        ));
    }
    let rest = changes.len().saturating_sub(NAMED);
    if rest > 0 {
        named.push(format!("і ще позицій: {rest}"));
    }
    Ok(Some(format!(
        "Облікова кількість на {} змінилася після звіряльної відомості інвентаризації {}: {}. Оновіть облікову кількість в інвентаризації й переоформіть звіряльну відомість і протокол",
        format_date_ua(count.date),
        count.number,
        named.join("; ")
    )))
}

/// Refuses to enter results «на підставі» a count whose sheet no longer matches the books.
pub(crate) fn refuse_changed(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    count: &Document,
) -> Result<()> {
    match changed_text(ctx, count)? {
        Some(text) => Err(Error::business(text)),
        None => Ok(()),
    }
}

/// The notice of a count whose sheet no longer matches the books: on the form of the count, at the
/// closing of its month and on its posted results.
pub(crate) fn changed_notice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    count: &Document,
) -> Result<Option<Notice>> {
    Ok(changed_text(ctx, count)?.map(|text| Notice::new(InventoryNotice::CountBookChanged, text)))
}

/// The count `doc` is entered «на підставі» of (`None` for another base document or none).
fn count_of(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Option<Document>> {
    let Some(base) = doc.based_on else {
        return Ok(None);
    };
    Ok(ctx
        .document_opt(&base)?
        .filter(|d| d.doc_type == InventoryCount::CODE))
}

/// The check of a document of results before it is posted: the sheet of its count must still match
/// the books. A document posted already keeps its figures (a repost must not refuse what the books
/// contain): it is warned about ([`results_warning`]).
pub(crate) fn check_results(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    if doc.status == DocStatus::Posted {
        return Ok(());
    }
    if let Some(count) = count_of(ctx, doc)?
        && let Some(text) = changed_text(ctx, &count)?
    {
        errors.push(FieldError::new("basedOn", text));
    }
    Ok(())
}

/// The warning under a posted document of results: its count no longer matches the books, or was
/// refreshed and the documents entered on its basis record more than it found.
pub(crate) fn results_warning(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Notice>> {
    let Some(count) = count_of(ctx, doc)? else {
        return Ok(None);
    };
    match changed_notice(ctx, &count)? {
        Some(changed) => Ok(Some(changed)),
        None => super::excess_notice(ctx, &count, Some(doc)),
    }
}

/// The command of the form of the count that takes the current book figures.
pub(super) fn refresh_command() -> DocumentCommand {
    DocumentCommand::new(REFRESH_COUNT, "Оновити облікову кількість")
        .hint("Перечитує облікові залишки складу на дату інвентаризації; фактична кількість і перелік товарів не змінюються. Після запису переоформіть звіряльну відомість і протокол")
        .needs(&[InventoryCountHeader::F.warehouse.name()])
}
