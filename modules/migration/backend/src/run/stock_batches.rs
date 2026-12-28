//! The batches of a stock balance. BAS keeps them in the third subconto of its stock accounts
//! («Партії»: the receipt with its date). Under FIFO and under the identified cost the cost of an
//! issue is the cost of its own batch (НП(С)БО 9 п. 17, 20), so the batches of an item in a
//! warehouse are not averaged: «Введення залишків» makes one batch per document, and the batches go
//! to the documents by the date of their receipt, the earliest to the first one. A balance whose
//! batches cannot be put in order goes as one batch, with a warning.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::core_docs::StockLine;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::FieldSet;

use super::documents::{DocRow, DocTable};
use crate::report::Place;

/// The rows of a balance with the same values beyond the subconto of our account: a batch.
#[derive(Debug, Clone)]
pub(super) struct Batch {
    pub(super) place: Place,
    /// Those values, normalized: «партія від 05.11.2025».
    pub(super) names: Vec<String>,
    pub(super) amount: Amount,
    pub(super) qty: Qty,
}

/// The batches in the order of their receipt up to `on`, `None` when it is not known or when a
/// batch has no quantity or no cost of its own (a balance turned red in the old program).
pub(super) fn by_receipt(batches: &[Batch], on: NaiveDate) -> Option<Vec<&Batch>> {
    let mut dated = batches
        .iter()
        .map(|b| {
            let date = received(&b.names).filter(|d| *d <= on)?;
            (b.qty.is_positive() && b.amount.is_positive()).then_some((date, b))
        })
        .collect::<Option<Vec<_>>>()?;
    // Batches of one day keep the order of the file.
    dated.sort_by_key(|(date, _)| *date);
    Some(dated.into_iter().map(|(_, b)| b).collect())
}

/// The only date that the names of a batch carry («Надходження 0000-000012 від 05.11.2025
/// 10:15:00»). Two different dates (a contract, a date of expiry) do not tell the receipt.
fn received(names: &[String]) -> Option<NaiveDate> {
    let words = names
        .iter()
        .flat_map(|n| n.split(|c: char| !c.is_ascii_digit() && c != '.'))
        .map(|word| word.trim_matches('.'))
        .filter(|word| word.len() == "05.11.2025".len());
    let mut found = None;
    for word in words {
        if let Some(date) = dates::parse_written(word) {
            if found.is_some_and(|d| d != date) {
                return None;
            }
            found = Some(date);
        }
    }
    found
}

/// Whether one of the two sets of rows of an account is the other with its batches put together:
/// the same quantity and amount of every item in every warehouse, and one of them is in one
/// document. Such a balance is already transferred.
pub(super) fn same_together(old: &[DocRow], new: &[DocRow]) -> Result<bool> {
    let whole = |rows: &[DocRow]| rows.iter().all(|r| r.layer == 0);
    let stock = |rows: &[DocRow]| rows.iter().all(|r| r.table == DocTable::Stock);
    if !(stock(old) && stock(new) && (whole(old) || whole(new))) {
        return Ok(false);
    }
    Ok(together(old)? == together(new)?)
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct StockPlace {
    warehouse: Option<Id>,
    item: Option<Id>,
}

/// The quantity and the amount of every item in every warehouse, whatever the batches.
fn together(rows: &[DocRow]) -> Result<BTreeMap<StockPlace, (Qty, Amount)>> {
    let mut sums = BTreeMap::new();
    for r in rows {
        let line = StockLine::read_draft(&r.row).strict()?;
        let place = StockPlace {
            warehouse: line.warehouse.map(|w| w.id()),
            item: line.item.map(|i| i.id()),
        };
        let sum = sums.entry(place).or_insert((Qty::ZERO, Amount::ZERO));
        if let Some(qty) = line.qty {
            sum.0 += qty;
        }
        if let Some(amount) = line.amount {
            sum.1 += amount;
        }
    }
    Ok(sums)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(name: &str, qty: i64, amount: i64) -> Batch {
        Batch {
            place: Place::default(),
            names: vec![name.to_string()],
            amount: Amount::from_scaled(amount),
            qty: Qty::from_scaled(qty),
        }
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).expect("a date")
    }

    #[test]
    fn the_receipt_is_the_only_date_of_the_name() {
        let of = |name: &str| received(&[name.to_string()]);
        let november = Some(day(2025, 11, 5));
        assert_eq!(of("партія від 05.11.2025"), november);
        assert_eq!(
            of("надходження 0000-000012 від 05.11.2025 10:15:00"),
            november
        );
        assert_eq!(of("поступление от 05.11.2025."), november);
        assert_eq!(of("партія 12"), None);
        assert_eq!(of("від 05.11.2025, придатна до 05.11.2026"), None);
        assert_eq!(of("від 45.11.2025"), None);
    }

    #[test]
    fn batches_go_by_receipt_or_not_at_all() {
        let on = day(2025, 12, 31);
        let (late, early) = (
            batch("від 10.12.2025", 40_000, 210_000),
            batch("від 05.11.2025", 60_000, 300_000),
        );
        let both = [late.clone(), early.clone()];
        let ordered = by_receipt(&both, on).expect("both are dated");
        assert_eq!(ordered[0].names, early.names);
        assert_eq!(ordered[1].names, late.names);

        assert!(by_receipt(&[late.clone(), batch("без дати", 1_000, 100)], on).is_none());
        assert!(by_receipt(&[late.clone(), batch("від 05.11.2025", -1_000, 100)], on).is_none());
        assert!(by_receipt(&[late, batch("від 05.01.2026", 1_000, 100)], on).is_none());
    }
}
