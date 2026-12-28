//! The remainder of a base of the module for a document entered «на підставі» it: how much of every
//! row of the base is left to use, return or report.
//!
//! The inventories at an agent, at a processor and of another owner with us are one pool per
//! contract, so a row of the base leaves the smaller of two quantities: the row less what the posted
//! documents on the same base took, and what the contract still has on the date of the new document
//! (a document that names no base, a shortage written off, take from the pool as well).

use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldId, Ref, TypedRow};

/// A quantity of an item.
pub(crate) type ItemQty = (Ref<Item>, Qty);

/// The rows of a document type that take from a base: the table, its item and the columns whose sum
/// a row takes («Використано» and «Повернуто замовникові» of a report of a processor).
pub(crate) struct TakingRows<'a> {
    pub doc_type: &'static str,
    pub table: &'static str,
    pub item: FieldId<Ref<Item>>,
    pub qty: &'a [FieldId<Qty>],
}

/// What the documents `took` (`module_sdk_ledger::typed::Taken`: posted, of any date, apart from the
/// document being entered) took of every item, by the rows `by` of their types.
pub(crate) fn taken_items(took: &[Document], by: &[TakingRows<'_>]) -> Result<Vec<ItemQty>> {
    let mut taken = Vec::new();
    for doc in took {
        let Some(rows) = by.iter().find(|b| b.doc_type == doc.doc_type) else {
            continue;
        };
        for row in doc.rows(rows.table) {
            let Some(item) = row.read(rows.item)? else {
                continue;
            };
            for field in rows.qty {
                if let Some(qty) = row.read(*field)? {
                    add(&mut taken, item, qty);
                }
            }
        }
    }
    Ok(taken)
}

fn add(items: &mut Vec<ItemQty>, item: Ref<Item>, qty: Qty) {
    match items.iter_mut().find(|(i, _)| *i == item) {
        Some(had) => had.1 += qty,
        None => items.push((item, qty)),
    }
}

/// Takes up to `qty` of the item from the pool and returns how much it took.
fn draw(pool: &mut [ItemQty], item: Ref<Item>, qty: Qty) -> Qty {
    match pool.iter_mut().find(|(i, _)| *i == item) {
        Some(left) => {
            let drawn = left.1.min_of(qty).max_of(Qty::ZERO);
            left.1 -= drawn;
            drawn
        }
        None => Qty::ZERO,
    }
}

/// What is left of every row of the base (`rows`: the item and the quantity, blank in a row not
/// filled): `taken` is deducted from the rows of its item starting with the first, and a row gets no
/// more than `held`, what the contract still has of the item (`None`: the base names no contract).
/// A row taken in full is left with zero.
pub(crate) fn left_of_rows(
    rows: impl IntoIterator<Item = (Option<Ref<Item>>, Option<Qty>)>,
    mut taken: Vec<ItemQty>,
    mut held: Option<Vec<ItemQty>>,
) -> Vec<Qty> {
    rows.into_iter()
        .map(|(item, qty)| {
            let (Some(item), Some(qty)) = (item, qty) else {
                return Qty::ZERO;
            };
            let left = qty - draw(&mut taken, item, qty);
            match held.as_mut() {
                Some(held) => draw(held, item, left),
                None => left,
            }
        })
        .collect()
}

/// The rows of a new document for what is left of the base: `make` writes a row of the base with
/// its quantity left; a row with nothing left is not offered.
pub(crate) fn rows_left<'a, R: 'a>(
    rows: impl IntoIterator<Item = &'a R>,
    left: &[Qty],
    make: impl Fn(&R, Qty) -> Row,
) -> Vec<Row> {
    rows.into_iter()
        .zip(left)
        .filter(|(_, qty)| qty.is_positive())
        .map(|(row, qty)| make(row, *qty))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn qty(v: i64) -> Qty {
        Qty::from_int(v)
    }

    #[test]
    fn a_row_leaves_the_smaller_of_the_base_and_the_pool() {
        let (a, b) = (Ref::<Item>::new(Id::new()), Ref::<Item>::new(Id::new()));
        let rows = [
            (Some(a), Some(qty(10))),
            (Some(a), Some(qty(5))),
            (Some(b), Some(qty(7))),
            (None, Some(qty(1))),
        ];
        // 12 of `a` are taken: the first row is gone, the second leaves 3; the pool has only 2.
        assert_eq!(
            left_of_rows(
                rows,
                vec![(a, qty(12))],
                Some(vec![(a, qty(2)), (b, qty(9))])
            ),
            vec![Qty::ZERO, qty(2), qty(7), Qty::ZERO]
        );
        // Without a contract the base alone decides.
        assert_eq!(
            left_of_rows(rows, Vec::new(), None),
            vec![qty(10), qty(5), qty(7), Qty::ZERO]
        );
        // An item the pool does not have is not offered.
        assert_eq!(
            left_of_rows(rows, Vec::new(), Some(Vec::new())),
            vec![Qty::ZERO; 4]
        );
    }
}
