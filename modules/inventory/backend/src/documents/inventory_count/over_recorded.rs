//! The posted results that record more than their count found. A back-dated document may take a
//! shortage or a surplus away: after «Оновити облікову кількість» the sheet matches the books
//! again, and the documents posted on the former differences stay as they are. The results are
//! recorded by the differences of the sheet (Положення № 879, розд. IV п. 1, 3), so the closing of
//! the month and the documents themselves say what is recorded in excess. Less than the count found
//! is not an error: the rest is written off later or by another document.

use std::collections::BTreeMap;

use module_sdk_ledger::format::qty;
use module_sdk_ledger::kernel::format_date_ua;
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref, TypedRow};

use super::book_changes::{NAMED, book_changes};
use super::{CountRow, InventoryCountTables};
use crate::documents::regrading_offset::{Offsets, RegradingOffset, offsets_in};
use crate::documents::{StockSurplus, StockWriteoff, stock_surplus, stock_writeoff};
use crate::rules::notices::InventoryNotice;

/// A side of the differences of a count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Shortage,
    Surplus,
}

impl Side {
    /// The quantity of this side in the difference «actual − book».
    fn of(self, diff: Qty) -> Qty {
        let side = match self {
            Side::Shortage => -diff,
            Side::Surplus => diff,
        };
        side.max_of(Qty::ZERO)
    }

    /// «нестача 0, а списано 10»; `offset` — the offsets of a regrading took a part of it.
    fn text(self, found: Qty, recorded: Qty, offset: bool) -> String {
        let (difference, done) = match self {
            Side::Shortage => ("нестача", "списано"),
            Side::Surplus => ("лишок", "оприбутковано"),
        };
        let offset = if offset {
            " чи зараховано"
        } else {
            ""
        };
        format!(
            "{difference} {}, а {done}{offset} {}",
            qty(found),
            qty(recorded)
        )
    }
}

/// The items of `count` with more recorded on `side` by the posted `results` than the sheet has.
fn excess(count: &Document, results: &[Document], side: Side) -> Result<Vec<(Ref<Item>, String)>> {
    let (short, surplus) = offsets_in(results)?;
    let (recorded, offsets): (Offsets, Offsets) = match side {
        Side::Shortage => (stock_writeoff::recorded_in(results)?, short),
        Side::Surplus => (stock_surplus::recorded_in(results)?, surplus),
    };
    let text = |item: &Ref<Item>, found, done| side.text(found, done, offsets.contains_key(item));
    let r = CountRow::F;
    let mut out = Vec::new();
    let mut sheet: BTreeMap<Id, Qty> = BTreeMap::new();
    for row in count.rows(InventoryCountTables::F.goods.name()) {
        let Some(item) = row.read(r.item)? else {
            continue;
        };
        // A row not counted yet has no difference.
        let diff = match (row.read(r.actual_qty)?, row.read(r.book_qty)?) {
            (Some(actual), Some(book)) => actual - book,
            (_, _) => Qty::ZERO,
        };
        sheet.insert(item.id(), side.of(diff));
        if let Some(done) = recorded.get(&item)
            && *done > side.of(diff)
        {
            out.push((item, text(&item, side.of(diff), *done)));
        }
    }
    // An item the count has no row of any more: nothing was found, whatever is recorded.
    let mut gone: Vec<_> = recorded
        .into_iter()
        .filter(|(item, done)| done.is_positive() && !sheet.contains_key(&item.id()))
        .collect();
    gone.sort_by_key(|(item, _)| item.id());
    out.extend(
        gone.into_iter()
            .map(|(item, done)| (item, text(&item, Qty::ZERO, done))),
    );
    Ok(out)
}

/// The notice about the results posted on `count` in excess of its differences; `by` is the
/// document that shows it, which names its own side only (`None` — the closing, both sides). `None`
/// also while the sheet does not match the books: then the count is refreshed first, and its
/// differences are not known yet ([`super::changed_notice`]).
pub(crate) fn excess_notice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    count: &Document,
    by: Option<&Document>,
) -> Result<Option<Notice>> {
    let results: Vec<Document> = ctx
        .documents_based_on(&count.id)?
        .into_iter()
        // The document being posted counts as it is now, not as it is stored.
        .filter(|d| by.is_none_or(|by| by.id != d.id))
        .filter(|d| d.is_posted() && !d.deletion_mark)
        .chain(by.cloned())
        .collect();
    if results.is_empty() || !book_changes(ctx, count)?.is_empty() {
        return Ok(None);
    }
    let sides: &[Side] = match by.map(|d| d.doc_type.as_str()) {
        Some(StockWriteoff::CODE) => &[Side::Shortage],
        Some(StockSurplus::CODE) => &[Side::Surplus],
        Some(_) | None => &[Side::Shortage, Side::Surplus],
    };
    let mut found = Vec::new();
    for side in sides {
        found.extend(excess(count, &results, *side)?);
    }
    if found.is_empty() {
        return Ok(None);
    }
    Ok(Some(Notice::new(
        InventoryNotice::ResultsExceedCount,
        format!(
            "На підставі інвентаризації {} від {} проведено більше, ніж вона знайшла: {}. Виправте або скасуйте документи на її підставі: {}",
            count.number,
            format_date_ua(count.date),
            named_items(ctx, &found)?,
            numbers(&results)
        ),
    )))
}

/// The first items of the notice by name, and how many more there are.
fn named_items(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    found: &[(Ref<Item>, String)],
) -> Result<String> {
    let mut named = Vec::new();
    for (item, text) in found.iter().take(NAMED) {
        named.push(format!("{} — {text}", ctx.repr(&item.id().to_string())?));
    }
    let rest = found.len().saturating_sub(NAMED);
    if rest > 0 {
        named.push(format!("і ще позицій: {rest}"));
    }
    Ok(named.join("; "))
}

/// The numbers of the documents that the notice asks to correct.
fn numbers(results: &[Document]) -> String {
    let kinds = [
        StockWriteoff::CODE,
        StockSurplus::CODE,
        RegradingOffset::CODE,
    ];
    let numbers: Vec<&str> = results
        .iter()
        .filter(|d| kinds.contains(&d.doc_type.as_str()))
        .map(|d| d.number.as_str())
        .collect();
    numbers.join(", ")
}
