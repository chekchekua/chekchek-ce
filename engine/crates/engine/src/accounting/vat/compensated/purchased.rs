//! What the goods and services spent on a product were bought with: the part of their cost bought
//! with VAT, by the rate of the purchase.
//!
//! **Basis.** п. 198.5 ПКУ, абз. 1: the liabilities are charged on the goods and services
//! «придбаними … з податком на додану вартість», and п. 189.1 takes the base «виходячи з вартості
//! їх придбання». An own product has no purchase price, but the raw materials and the services in
//! its cost have: each joins the base at the rate it was bought at (Порядок № 1307 п. 16 пп. 8:
//! «згідно з основною ставкою податку та ставками податку 7 і 14 відсотків»), and what was bought
//! without VAT and the salary give nothing. The module of the production asks here about its issues
//! of materials ([`issued_purchases`]) and about the services debited to a product
//! ([`service_purchases`]).

use std::collections::BTreeMap;

use kernel::{Amount, Exact, Id, Period, Qty, Rounding};

use super::{Covered, DocParts, own_receipts};
use crate::accounting::kinds::ExpenseItem;
use crate::accounting::ports::ProductMaterials;
use crate::accounting::stock::register::StockRecord;
use crate::accounting::stock::{COSTING, COVER_OF};
use crate::accounting::vat::VatRates;
use crate::accounting::vat::conditional::{BatchCosts, ConditionalLine, charged_cost};
use crate::accounting::vat::goods_vat::{goods_vat, net_by_rate, services_by_rate};
use crate::accounting::vat::item_rate_of;
use crate::accounting::vat::rates::VatRate;
use crate::error::Result;
use crate::kinds::Item;
use crate::platform::analytics::CostAddress;
use crate::platform::document::{CostingRequest, Document};
use crate::posting::PostingReads;
use crate::typed::{Kind, Ref};

/// The part of a cost bought with VAT, by the rate of the purchase.
pub type ByRate = BTreeMap<VatRate, Amount>;

/// The products whose composition is being counted, from the product asked about inwards, each with
/// the month of its output. A product may be made of itself (stale bread ground into crumbs, the
/// crumbs put into new bread), so the walk through the semi-finished products must end:
/// [`ProductMaterials::purchased_cost`] gives no composition to a product already on the path.
pub type MadeInto = [(Id, Period)];

/// The goods of one costing request of a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedPurchase {
    /// The cost the costing wrote off.
    pub written: Amount,
    /// Its part bought with VAT. A part whose credit is still pending is here too.
    pub by_rate: ByRate,
}

/// The cost of one request and its batches.
type Written = (Amount, BatchCosts);

/// Returns the goods `wanted` (the item and the quantity of a row) that the posted document `doc`
/// issued from the stock, with the part of their cost bought with VAT. The other rows are not
/// counted: the document may issue the materials of a semi-finished product and that product itself.
/// `inside` is the path of the products the goods went into ([`MadeInto`]). Under FIFO the batches name their purchases. Under the
/// average cost the goods bought with VAT and without it are taken in the proportion they lay in
/// the stock ([`DocParts::part`]), and the rates in the proportion of the purchases of the item.
pub fn issued_purchases(
    ctx: &dyn PostingReads,
    doc: &Document,
    wanted: &[(Id, Qty)],
    inside: &MadeInto,
) -> Result<Vec<IssuedPurchase>> {
    let mut requests: Vec<CostingRequest> = ctx
        .recorder_costing_requests(&doc.id)?
        .into_iter()
        .map(|r| r.request)
        .filter(|r| r.register == StockRecord::CODE)
        .collect();
    requests.sort_by_key(|r| r.line_no);
    let written = written_off(ctx, doc)?;
    let mut parts = DocParts::new(doc, requests.iter().map(|r| r.item));
    let mut wanted = wanted.to_vec();
    let mut out = Vec::with_capacity(wanted.len());
    for r in &requests {
        // Every row takes its units from the purchases, so the rows after it see what is left.
        let part = parts.part(ctx, Ref::new(r.item), r.qty, r.warehouse()?.map(Ref::new))?;
        let Some(at) = wanted.iter().position(|w| *w == (r.item, r.qty)) else {
            continue;
        };
        wanted.drain(at..=at);
        let (cost, batches) = match written.get(&r.line_no) {
            Some(written) => written.clone(),
            // The costing wrote nothing off for the request: it has no cost.
            None => Written::default(),
        };
        let by_rate = request_by_rate(ctx, doc, &part, r, (cost, &batches), inside)?;
        out.push(IssuedPurchase {
            written: cost,
            by_rate,
        });
    }
    Ok(out)
}

/// What the costing wrote off for the requests of `doc`, by their lines. A later correction by a
/// receipt that covered a shortage is not in it.
fn written_off(ctx: &dyn PostingReads, doc: &Document) -> Result<BTreeMap<i64, Written>> {
    let f = StockRecord::F;
    let mut out: BTreeMap<i64, Written> = BTreeMap::new();
    for m in ctx.recorder_movements(&doc.id)? {
        let correction = m.attrs.as_ref().is_some_and(|a| a.get(COVER_OF).is_some());
        if m.source != COSTING || m.register != StockRecord::CODE || m.sign >= 0 || correction {
            continue;
        }
        let amount = m.row.amount(f.amount.name())?;
        let (cost, batches) = out.entry(m.line_no).or_default();
        *cost += amount;
        if let Some(batch) = m.row.dim_id(f.batch.name())? {
            let e = batches.entry(batch).or_insert((Qty::ZERO, Amount::ZERO));
            e.0 += m.row.qty(f.qty.name())?;
            e.1 += amount;
        }
    }
    Ok(out)
}

/// The part of the cost of one request bought with VAT, by rate.
fn request_by_rate(
    ctx: &dyn PostingReads,
    doc: &Document,
    part: &Covered,
    r: &CostingRequest,
    (written, batches): (Amount, &BatchCosts),
    inside: &MadeInto,
) -> Result<ByRate> {
    let item: Ref<Item> = Ref::new(r.item);
    if !written.is_positive() {
        return Ok(ByRate::new());
    }
    if super::is_product(ctx, &r.item)? {
        return semi_by_rate(ctx, doc, r, written, inside);
    }
    let rates = VatRates::on(ctx, doc.date)?;
    let card = item_rate_of(ctx, item, &rates)?;
    let line = ConditionalLine {
        rate: card,
        min_base: None,
    };
    let by_batch = Some(batches).filter(|b| !b.is_empty());
    let pending = part.pending_qty().min_of(r.qty).share_of(r.qty, written);
    let charged = charged_cost(r.qty, part, written, line, by_batch).0 + pending;
    let weights = if batches.is_empty() {
        weights_of_purchases(ctx, doc, item, card)?
    } else {
        weights_of_batches(ctx, batches, item, card)?
    };
    Ok(divided(charged.min_of(written), &weights))
}

/// An own semi-finished product issued into another product: the purchases in it, not more than its
/// cost; without a composition of its own (or inside itself, [`MadeInto`]), the materials of its plan at the rate of its card.
fn semi_by_rate(
    ctx: &dyn PostingReads,
    doc: &Document,
    r: &CostingRequest,
    written: Amount,
    inside: &MadeInto,
) -> Result<ByRate> {
    let item: Ref<Item> = Ref::new(r.item);
    let Some(port) = ctx.port::<dyn ProductMaterials>() else {
        return Ok(ByRate::new());
    };
    let by_rate = match port.purchased_cost(ctx, &doc.org, item, r.qty, doc.date, inside)? {
        Some(by_rate) => by_rate,
        None => {
            let rates = VatRates::on(ctx, doc.date)?;
            let card = item_rate_of(ctx, item, &rates)?;
            let materials = port.materials_cost(ctx, &doc.org, item, r.qty, doc.date)?;
            ByRate::from([(card, materials)])
        }
    };
    let total = by_rate.values().fold(Amount::ZERO, |acc, a| acc + *a);
    let weights = by_rate
        .iter()
        .map(|(rate, a)| (*rate, Exact::from(*a)))
        .collect();
    Ok(divided(total.min_of(written), &weights))
}

/// The weights of the rates of the batches of a row: the cost taken from a batch, its part bought
/// with VAT ([`goods_vat`]), by the rates of the rows of the purchase.
fn weights_of_batches(
    ctx: &dyn PostingReads,
    batches: &BatchCosts,
    item: Ref<Item>,
    card: VatRate,
) -> Result<BTreeMap<VatRate, Exact>> {
    let mut out: BTreeMap<VatRate, Exact> = BTreeMap::new();
    for (batch, (_, cost)) in batches {
        let with_vat = goods_vat(ctx, batch, item)?.split_cost(*cost).0;
        if !with_vat.is_positive() {
            continue;
        }
        for (rate, a) in divided(
            with_vat,
            &weights_of_document(ctx, batch, item, (card, with_vat))?,
        ) {
            *out.entry(rate).or_insert(Exact::ZERO) += Exact::from(a);
        }
    }
    Ok(out)
}

/// The weights of the rates of all the purchases of the item with VAT through the date of `doc`.
pub(super) fn weights_of_purchases(
    ctx: &dyn PostingReads,
    doc: &Document,
    item: Ref<Item>,
    card: VatRate,
) -> Result<BTreeMap<VatRate, Exact>> {
    let mut out: BTreeMap<VatRate, Exact> = BTreeMap::new();
    let mut seen: Vec<Id> = Vec::new();
    for (receipt, _) in own_receipts(ctx, &doc.org, item, doc.date)? {
        if seen.contains(&receipt) {
            continue;
        }
        seen.push(receipt);
        if goods_vat(ctx, &receipt, item)?.is_without_vat() {
            continue;
        }
        let cost = received_for(ctx, &receipt, item)?;
        for (rate, weight) in weights_of_document(ctx, &receipt, item, (card, cost))? {
            *out.entry(rate).or_insert(Exact::ZERO) += weight;
        }
    }
    Ok(out)
}

/// The cost at which the document `receipt` brought `item` to the stock.
fn received_for(ctx: &dyn PostingReads, receipt: &Id, item: Ref<Item>) -> Result<Amount> {
    let f = StockRecord::F;
    let mut cost = Amount::ZERO;
    for m in ctx.recorder_movements(receipt)? {
        if m.register == StockRecord::CODE
            && m.sign > 0
            && m.source != COSTING
            && m.row.dim_id(f.item.name())? == Some(item.id())
        {
            cost += m.row.amount(f.amount.name())?;
        }
    }
    Ok(cost)
}

/// The amounts without VAT of the rows of `item` in the document `id`, by rate. A document that
/// names no rate (a surplus, an opening balance) gives the rate of the card for its `cost`.
pub(super) fn weights_of_document(
    ctx: &dyn PostingReads,
    id: &Id,
    item: Ref<Item>,
    (card, cost): (VatRate, Amount),
) -> Result<BTreeMap<VatRate, Exact>> {
    let mut out: BTreeMap<VatRate, Exact> = BTreeMap::new();
    if let Some(doc) = ctx.document_opt(id)? {
        for (rate, net) in net_by_rate(&doc, item)? {
            *out.entry(rate).or_insert(Exact::ZERO) += Exact::from(net);
        }
    }
    if out.is_empty() {
        out.insert(card, Exact::from(cost));
    }
    Ok(out)
}

/// `total` in proportion to `weights`, rounded to the kopeck, the last rate taking the rest.
pub(super) fn divided(total: Amount, weights: &BTreeMap<VatRate, Exact>) -> ByRate {
    let mut out = ByRate::new();
    if !total.is_positive() {
        return out;
    }
    let sum = weights.values().fold(Exact::ZERO, |acc, w| acc + *w);
    let mut left = total;
    let last = weights.len().saturating_sub(1);
    for (i, (rate, weight)) in weights.iter().enumerate() {
        let share = match weight.checked_div(sum) {
            Some(f) if i != last => (Exact::from(total) * f).round(Rounding::Kopeck),
            Some(_) | None => left,
        };
        left -= share;
        if share.is_positive() {
            out.insert(*rate, share);
        }
    }
    out
}

/// Returns the services of the purchase `doc` debited to `product`, bought with VAT: the expense
/// item, the rate and the cost without VAT (the packing by another enterprise). Empty for a
/// document that is not a purchase with VAT.
pub fn service_purchases(
    ctx: &dyn PostingReads,
    doc: &Document,
    product: Ref<Item>,
) -> Result<Vec<(Option<Id>, VatRate, Amount)>> {
    let of_product = |to: &CostAddress| to.analytics.get(Item::CODE) == Some(product.id());
    Ok(services_by_rate(ctx, doc)?
        .into_iter()
        .filter(|(to, _, _)| of_product(to))
        .map(|(to, rate, net)| (to.analytics.get(ExpenseItem::CODE), rate, net))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amount(n: i64) -> Amount {
        Amount::from_int(n)
    }

    #[test]
    fn a_cost_is_divided_by_the_rates_to_the_kopeck() {
        // 100,00 in the proportion 1 : 2 = 33,33 and 66,67.
        let weights = BTreeMap::from([
            (VatRate::Twenty, Exact::from(amount(2))),
            (VatRate::Fourteen, Exact::from(amount(1))),
        ]);
        let out = divided(amount(100), &weights);
        assert_eq!(
            out.values().fold(Amount::ZERO, |acc, a| acc + *a),
            amount(100)
        );
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn nothing_bought_with_vat_gives_no_rate() {
        assert!(divided(amount(100), &BTreeMap::new()).is_empty());
        assert!(
            divided(
                Amount::ZERO,
                &BTreeMap::from([(VatRate::Seven, Exact::from(amount(1)))])
            )
            .is_empty()
        );
    }
}
