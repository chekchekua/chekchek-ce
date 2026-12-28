//! Splits a level step's Кт 23 by the balance rows of 23 as read. The step works on 23 by the key
//! (division, product, article), where the policy's default division stands in for an entry without
//! a division ([`MonthData::division`]). The credit of a key goes back to the rows the entries were
//! posted to, so every row of 23 closes, not only the key (Інструкція № 291, рах. 23 — аналітика
//! «за видами виробництв, за статтями витрат і видами або групами продукції», «на великих
//! виробництвах … за підрозділами»).

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::gl::{CarriedSide, allocate_table_regulated};
use module_sdk_ledger::prelude::*;

use super::cost_objects::ObjectCosts;
use crate::queries::month_data::{Key23, MonthData};

/// Which credits of 23 a pass splits. The direct costs without a product are split before they reach
/// the products, so that every product knows whose costs it received.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Credits {
    /// The direct costs without a product (the first allocation of the step).
    WithoutProduct,
    /// The costs of the products.
    OfProducts,
}

/// The step's entries with every credit of 23 split by the balance rows of its key and the debits of
/// the step on the key. The credits of a key and what stays on it at the end of the month are the
/// parts of one table ([`allocate_table_regulated`]): each credit keeps its amount, and each row
/// ends with its share of what stays. A key whose only row has the key's division is left as it
/// is. The entries keep their order.
///
/// The rows of the works not handed over are passed by ([`ObjectCosts::is_held`]). The cost of
/// sales takes the cost object of the row it is credited from.
pub(super) fn credit23_by_rows(
    data: &MonthData,
    objects: &ObjectCosts,
    credits: Credits,
    gl: Vec<GlEntry>,
) -> Result<Vec<GlEntry>> {
    let in_scope = |key: &Key23| key.1.is_some() == matches!(credits, Credits::OfProducts);
    let mut by_key: BTreeMap<Key23, Vec<usize>> = BTreeMap::new();
    for (i, e) in gl.iter().enumerate() {
        if acc::PRODUCTION.covers(&e.cr) && !has_side(&e.credit_side()) {
            let key = data.key23(&e.cr_sub);
            if in_scope(&key) {
                by_key.entry(key).or_default().push(i);
            }
        }
    }

    let mut split: Vec<Option<Vec<GlEntry>>> = vec![None; gl.len()];
    for (key, indices) in by_key {
        let rows = rows_of(data, objects, &key, &gl);
        if rows.iter().all(|(side, _)| *side == default_row(&key)) {
            continue;
        }
        let parts: Vec<Amount> = indices.iter().map(|&i| gl[i].amount).collect();
        for (&i, by_row) in indices.iter().zip(cells(parts, &rows)?) {
            let by_row = rows.iter().zip(by_row).filter(|(_, part)| !part.is_zero());
            split[i] = Some(
                by_row
                    .map(|((side, _), part)| on_row(&gl[i], side, part))
                    .collect(),
            );
        }
    }

    let entries = gl.into_iter().zip(split);
    Ok(entries
        .flat_map(|(entry, parts)| parts.unwrap_or_else(|| vec![entry]))
        .collect())
}

/// Whether a side has more than its slots: a cost object or a set.
fn has_side(side: &CarriedSide) -> bool {
    side.carrier.is_some() || !side.dims().is_empty()
}

/// The row of a key that needs no split: the key's own division, no cost object, no set.
fn default_row((division, product, article): &Key23) -> CarriedSide {
    CarriedSide::plain([article.clone(), division.clone(), product.clone()])
}

/// The balance rows of a key that its credits take from, in a stable order.
fn rows_of(
    data: &MonthData,
    objects: &ObjectCosts,
    key: &Key23,
    gl: &[GlEntry],
) -> Vec<(CarriedSide, Amount)> {
    let mut rows: BTreeMap<CarriedSide, Amount> = BTreeMap::new();
    if let Some(as_read) = data.ledger.raw23.get(key) {
        let as_read = as_read.iter().filter(|(_, amount)| !amount.is_zero());
        rows.extend(as_read.map(|(side, amount)| (side.clone(), *amount)));
    }
    let transfers = objects.transfers().iter().map(|entry| (entry, true));
    let of_the_step = gl
        .iter()
        .map(|entry| (entry, has_side(&entry.credit_side())));
    for (entry, names_its_row) in transfers.chain(of_the_step) {
        if acc::PRODUCTION.covers(&entry.dr) && data.key23(&entry.dr_sub) == *key {
            *rows.entry(entry.debit_side()).or_default() += entry.amount;
        }
        if acc::PRODUCTION.covers(&entry.cr) && names_its_row && data.key23(&entry.cr_sub) == *key {
            *rows.entry(entry.credit_side()).or_default() -= entry.amount;
        }
    }

    rows.retain(|side, _| !objects.is_held(key, side));
    rows.into_iter().collect()
}

/// What each of `credits` takes of each row; what they leave stays on the rows by their shares.
fn cells(mut credits: Vec<Amount>, rows: &[(CarriedSide, Amount)]) -> Result<Vec<Vec<Amount>>> {
    let credited: Amount = credits.iter().copied().sum();
    let balance: Amount = rows.iter().map(|(_, amount)| *amount).sum();
    credits.push(balance - credited);

    let rows: Vec<(CarriedSide, Amount)> = (rows.iter())
        .map(|(side, amount)| (side.regulated(), *amount))
        .collect();
    allocate_table_regulated(&credits, &rows)
}

/// The part of an entry credited from a row.
fn on_row(entry: &GlEntry, row: &CarriedSide, part: Amount) -> GlEntry {
    let mut entry = entry.clone();
    entry.amount = part;
    let to_sales = acc::COST_OF_SERVICES.covers(&entry.dr)
        || acc::COST_OF_FINISHED_GOODS_SOLD.covers(&entry.dr);
    if to_sales && has_side(row) {
        let debit = row.with_sub(entry.dr_sub.clone());
        entry = entry.dr_carried(&debit);
    }
    entry.cr_carried(row)
}
