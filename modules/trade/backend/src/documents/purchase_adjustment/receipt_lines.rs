//! Which rows of the receipt a row of the adjustment changes. A receipt may hold one item in several
//! rows at different prices, and the supplier's discount changes the price of each of them (п. 192.1
//! ПКУ; НП(С)БО 9 п. 9): 10 units at 100,00 and 10 at 80,00 less 10 % give 100,00 + 80,00 = 180,00.
//!
//! The rows of an item are matched in this order:
//!
//! * the adjustment has as many rows of the item as the receipt: row by row, as «на підставі» fills
//!   them;
//! * the price before of a stored row names the row of the receipt (a row left after the others were
//!   removed from the form);
//! * the row of the receipt whose price is the nearest one the new price lowers (raises, for an
//!   increase);
//! * a quantity larger than any row of the receipt takes them in turn, and its price before is their
//!   average.

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::vat::VatRates;
use std::collections::BTreeMap;

use super::{GOODS, H, R, is_increase};
use crate::documents::codes::PURCHASE_ADJUSTMENT;
use crate::documents::common::{VatMode, compute_line, doc_vat_mode, effective_rate_of};
use crate::documents::model::LineFields;
use crate::documents::purchase_receipt::ReceiptGoodsRow;

/// A row of the receipt with its price after the adjustments so far.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReceiptLine {
    pub qty: Qty,
    pub price: Price,
    /// The code of the VAT rate under the mode of the receipt.
    pub rate: String,
}

/// The part of a row of the adjustment that changes one row of the receipt.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Part {
    line: usize,
    qty: Qty,
    price: Price,
    rate: String,
}

/// What a row of the adjustment changes: at least one part.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Matched {
    parts: Vec<Part>,
}

/// The change of the amounts of a row at one VAT rate.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct RateChange {
    pub rate: String,
    pub net: Amount,
    pub vat: Amount,
}

impl Matched {
    /// The price before the adjustment: the average one of several rows of the receipt.
    pub fn price(&self) -> Price {
        match self.parts.as_slice() {
            [part] => part.price,
            parts => {
                let qty: Qty = parts.iter().map(|p| p.qty).sum();
                let amount: Exact = parts
                    .iter()
                    .map(|p| Exact::from(p.price) * Exact::from(p.qty))
                    .sum();
                match amount.checked_div(Exact::from(qty)) {
                    Some(price) => price.to_price(),
                    // A row without a quantity has the price of its first part.
                    None => parts[0].price,
                }
            }
        }
    }

    /// The change of the amounts when the price becomes `new`, by the VAT rates of the parts. The
    /// parts of one price and rate are computed together, as one row.
    pub fn change(&self, rates: &VatRates, new: Price, mode: VatMode) -> Vec<RateChange> {
        let mut joined: Vec<(Qty, Price, &str)> = Vec::new();
        for p in &self.parts {
            match joined
                .iter_mut()
                .find(|(_, price, rate)| *price == p.price && *rate == p.rate)
            {
                Some((qty, _, _)) => *qty += p.qty,
                None => joined.push((p.qty, p.price, &p.rate)),
            }
        }
        // One new price for several rows may raise one of them and lower another: the change at a
        // rate is their sum.
        let mut changes: Vec<RateChange> = Vec::new();
        for (qty, price, rate) in joined {
            let before = compute_line(rates, qty, price, rate, mode);
            let after = compute_line(rates, qty, new, rate, mode);
            let (net, vat) = (after.net() - before.net(), after.vat - before.vat);
            match changes.iter_mut().find(|c| c.rate == rate) {
                Some(change) => {
                    change.net += net;
                    change.vat += vat;
                }
                None => changes.push(RateChange {
                    rate: rate.to_string(),
                    net,
                    vat,
                }),
            }
        }
        changes
    }

    /// The code of the VAT rate of the first part.
    pub fn first_rate(&self) -> &str {
        &self.parts[0].rate
    }
}

/// The rows of a receipt by item, with their prices after the adjustments before a document.
pub(super) struct ReceiptLines {
    by_item: BTreeMap<Id, Vec<ReceiptLine>>,
}

impl ReceiptLines {
    /// The rows of `receipt` with the prices after its posted adjustments before `doc`: a second
    /// adjustment changes the already changed price.
    pub fn before(ctx: &dyn BoundedReads, doc: &Document, receipt: &Document) -> Result<Self> {
        let mut lines = Self::of(ctx, receipt)?;
        // Reads the posted adjustments of the receipt from the link index (bounded), in the order
        // of the books; a posted document is never marked for deletion.
        for other in ctx.documents_referring(&receipt.id, PURCHASE_ADJUSTMENT, H.receipt.name())? {
            if other.status != DocStatus::Posted
                || other.org != doc.org
                || other.id == doc.id
                || (other.date, other.seq) >= (doc.date, doc.seq)
            {
                continue;
            }
            lines.reprice(&other)?;
        }
        Ok(lines)
    }

    fn of(ctx: &dyn BoundedReads, receipt: &Document) -> Result<Self> {
        let mode = doc_vat_mode(ctx, receipt)?;
        let mut by_item: BTreeMap<Id, Vec<ReceiptLine>> = BTreeMap::new();
        for row in receipt.rows(GOODS) {
            let Some(item) = row.read(ReceiptGoodsRow::F.item)? else {
                continue;
            };
            // The receipt is posted, so every row has its quantity and price.
            by_item.entry(item.id()).or_default().push(ReceiptLine {
                qty: row.read_req(LineFields::F.qty)?,
                price: row.read_req(LineFields::F.price)?,
                rate: effective_rate_of(row.read(LineFields::F.vat_rate)?, mode),
            });
        }
        Ok(ReceiptLines { by_item })
    }

    /// The rows of the receipt with `item`; none if the receipt does not have it.
    pub fn of_item(&self, item: Id) -> &[ReceiptLine] {
        match self.by_item.get(&item) {
            Some(lines) => lines,
            None => &[],
        }
    }

    /// The receipt has `item` at several prices.
    pub fn several_prices(&self, item: Id) -> bool {
        self.of_item(item)
            .windows(2)
            .any(|w| w[0].price != w[1].price)
    }

    /// The quantity of `item` in the receipt.
    pub fn qty(&self, item: Id) -> Qty {
        self.of_item(item).iter().map(|l| l.qty).sum()
    }

    /// The rows that `adjustment` changes take its new prices.
    fn reprice(&mut self, adjustment: &Document) -> Result<()> {
        let matched = self.matched(adjustment)?;
        for (row, matched) in adjustment.rows(GOODS).iter().zip(matched) {
            let (Some(item), Some(new), Some(matched)) =
                (row.read(R.item)?, row.read(R.new_price)?, matched)
            else {
                continue;
            };
            if let Some(lines) = self.by_item.get_mut(&item.id()) {
                for part in matched.parts {
                    lines[part.line].price = new;
                }
            }
        }
        Ok(())
    }

    /// What every goods row of `adjustment` changes, by the index of the row; `None` for a row
    /// without an item or with an item the receipt does not have.
    pub fn matched(&self, adjustment: &Document) -> Result<Vec<Option<Matched>>> {
        let increase = is_increase(adjustment)?;
        let mut wanted: BTreeMap<Id, Vec<(usize, Wanted)>> = BTreeMap::new();
        let rows = adjustment.rows(GOODS);
        for (i, row) in rows.iter().enumerate() {
            if let Some(item) = row.read(R.item)? {
                wanted.entry(item.id()).or_default().push((
                    i,
                    Wanted {
                        qty: row.read(R.qty)?,
                        old: row.read(R.old_price)?,
                        new: row.read(R.new_price)?,
                    },
                ));
            }
        }

        let mut out = vec![None; rows.len()];
        for (item, wanted) in wanted {
            let lines = self.of_item(item);
            if lines.is_empty() {
                continue;
            }
            let (indexes, wanted): (Vec<usize>, Vec<Wanted>) = wanted.into_iter().unzip();
            for (i, matched) in indexes
                .into_iter()
                .zip(match_rows(lines, &wanted, increase))
            {
                out[i] = Some(matched);
            }
        }
        Ok(out)
    }
}

/// A row of the adjustment to match: a draft may have no quantity or price yet.
#[derive(Debug, Clone, Copy)]
struct Wanted {
    qty: Option<Qty>,
    old: Option<Price>,
    new: Option<Price>,
}

/// Matches the rows `wanted` of one item to the rows `lines` of the receipt (at least one).
fn match_rows(lines: &[ReceiptLine], wanted: &[Wanted], increase: bool) -> Vec<Matched> {
    let mut left: Vec<Qty> = lines.iter().map(|l| l.qty).collect();
    let by_order = wanted.len() == lines.len()
        && wanted
            .iter()
            .zip(lines)
            .all(|(w, l)| w.qty.is_none_or(|q| q <= l.qty));
    wanted
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let line = if by_order {
                Some(i)
            } else {
                one_line(lines, &left, w, increase)
            };
            // A draft row without a quantity changes no amount yet.
            let qty: Qty = w.qty.into_iter().sum();
            let taken = match line {
                Some(line) => vec![(line, qty)],
                None => in_turn(&left, qty),
            };
            let parts = taken
                .into_iter()
                .map(|(line, qty)| {
                    left[line] = (left[line] - qty).max(Qty::ZERO);
                    Part {
                        line,
                        qty,
                        price: lines[line].price,
                        rate: lines[line].rate.clone(),
                    }
                })
                .collect();
            Matched { parts }
        })
        .collect()
}

/// The row of the receipt with enough quantity left for `w`: the one its price before names, else
/// the one with the nearest price that the new price changes in the direction of the adjustment.
fn one_line(lines: &[ReceiptLine], left: &[Qty], w: &Wanted, increase: bool) -> Option<usize> {
    let fits = |i: &usize| w.qty.is_none_or(|q| q <= left[*i]);
    let named = (0..lines.len())
        .filter(fits)
        .find(|i| w.old == Some(lines[*i].price));
    let changed = |i: &usize| {
        w.new.is_some_and(|new| {
            if increase {
                lines[*i].price <= new
            } else {
                lines[*i].price >= new
            }
        })
    };
    let nearest = || {
        let candidates = (0..lines.len()).filter(fits).filter(changed);
        if increase {
            // The first of equal prices.
            candidates.rev().max_by_key(|i| lines[*i].price)
        } else {
            candidates.min_by_key(|i| lines[*i].price)
        }
    };
    named
        .or_else(nearest)
        .or_else(|| (0..lines.len()).find(fits))
}

/// The rows of the receipt that `qty` takes in turn from the quantities `left`; what is above them
/// all stays on the last row (the check of the quantity refuses it).
fn in_turn(left: &[Qty], qty: Qty) -> Vec<(usize, Qty)> {
    let mut rest = qty;
    let mut out: Vec<(usize, Qty)> = Vec::new();
    for (i, l) in left.iter().enumerate() {
        let taken = (*l).min(rest);
        if taken.is_positive() {
            out.push((i, taken));
            rest -= taken;
        }
    }
    if rest.is_positive() || out.is_empty() {
        match out.last_mut() {
            Some((_, qty)) => *qty += rest,
            None => out.push((0, rest)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn line(qty: i64, price: &str) -> ReceiptLine {
        ReceiptLine {
            qty: Qty::from_int(qty),
            price: price.parse().unwrap(),
            rate: "20".to_string(),
        }
    }

    fn price(p: &str) -> Price {
        p.parse().unwrap()
    }

    fn wanted(qty: i64, old: Option<&str>, new: Option<&str>) -> Wanted {
        Wanted {
            qty: Some(Qty::from_int(qty)),
            old: old.map(price),
            new: new.map(price),
        }
    }

    /// The rows of the receipt and the price before of every row.
    fn matches(wanted: &[Wanted], increase: bool) -> Vec<(Vec<usize>, Price)> {
        let lines = [line(10, "100"), line(10, "80")];
        match_rows(&lines, wanted, increase)
            .iter()
            .map(|m| (m.parts.iter().map(|p| p.line).collect(), m.price()))
            .collect()
    }

    #[test]
    fn as_many_rows_as_in_the_receipt_go_row_by_row() {
        // The second row still holds the price before that an earlier release gave it.
        let rows = [
            wanted(4, Some("100"), Some("90")),
            wanted(4, Some("100"), Some("72")),
        ];
        assert_eq!(
            matches(&rows, false),
            vec![(vec![0], price("100.00")), (vec![1], price("80.00"))]
        );
    }

    #[test]
    fn a_row_left_alone_keeps_its_price_before() {
        assert_eq!(
            matches(&[wanted(10, Some("100"), Some("70"))], false),
            vec![(vec![0], price("100.00"))]
        );
    }

    #[test]
    fn a_new_row_takes_the_nearest_price_it_changes() {
        assert_eq!(
            matches(&[wanted(10, None, Some("72"))], false),
            vec![(vec![1], price("80.00"))]
        );
        assert_eq!(
            matches(&[wanted(10, None, Some("90"))], false),
            vec![(vec![0], price("100.00"))]
        );
        assert_eq!(
            matches(&[wanted(10, None, Some("88"))], true),
            vec![(vec![1], price("80.00"))]
        );
    }

    #[test]
    fn a_quantity_of_both_rows_has_their_average_price() {
        assert_eq!(
            matches(&[wanted(20, None, Some("81"))], false),
            vec![(vec![0, 1], price("90.00"))]
        );
    }
}
