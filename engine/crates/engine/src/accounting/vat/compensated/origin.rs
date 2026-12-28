//! What the goods of an item were bought as, for a place that keeps its own quantities outside the
//! register `stock`: a shop at sale prices (282 / 285). The shop replays its own movements over
//! [`StockParts`]; these functions say which parts its receipts bring.

use std::collections::BTreeMap;

use kernel::{Amount, Id, Moment, MomentBound, Qty};

use super::average::{AverageParts, ReceiptPools};
use super::is_fifo;
use crate::accounting::ports::PurchaseTaxInvoices;
use crate::accounting::stock::StockParts;
use crate::accounting::stock::register::StockRecord;
use crate::accounting::stock::vat_parts::Taken;
use crate::error::Result;
use crate::kinds::Item;
use crate::platform::ledger::registers::{DimFilter, MovementQuery};
use crate::posting::PostingReads;
use crate::typed::{AnyDocRef, Ref};

/// The parts of `qty` units of `item` that `receipt` brought for `cost`: by the rows and the tax
/// invoice of a purchase; a receipt that is no purchase (an opening balance, a surplus) counts as
/// bought with the credit, so the rate of the card decides. A purchase whose credit may be pending
/// at a later use keeps its own [`Pool::Pending`](crate::accounting::stock::vat_parts::Pool).
pub fn received_parts(
    ctx: &dyn PostingReads,
    receipt: AnyDocRef,
    item: Ref<Item>,
    (qty, cost): (Qty, Amount),
) -> Result<Taken> {
    let port = ctx.port::<dyn PurchaseTaxInvoices>();
    let (pools, _) = AverageParts::pools_of(ctx, port, &receipt.id(), item)?;
    let mut parts = StockParts::default();
    receive(&mut parts, pools, (qty, cost));
    Ok(all_of(&parts))
}

/// The parts of `item` that every document of `org` before `at` took out of the warehouses, by
/// document: under the weighted average cost, in proportion to the stock ([`AverageParts`]); under
/// FIFO, those of the batches it wrote off, at their cost.
pub fn issued_parts(
    ctx: &dyn PostingReads,
    org: &Id,
    item: Ref<Item>,
    at: Moment,
) -> Result<BTreeMap<Id, Taken>> {
    if !is_fifo(ctx, org, item, at.date)? {
        let parts = AverageParts::through(ctx, org, item, MomentBound::Before(at))?;
        return Ok(parts.issued);
    }

    let port = ctx.port::<dyn PurchaseTaxInvoices>();
    let query = MovementQuery::new(StockRecord::CODE, *org)
        .filter(DimFilter::new().eq(StockRecord::F.item.name(), item.id()))
        .through(MomentBound::Before(at));
    let mut batches: BTreeMap<Id, ReceiptPools> = BTreeMap::new();
    let mut issued: BTreeMap<Id, StockParts> = BTreeMap::new();
    for m in ctx.movements(&query)?.iter().filter(|m| m.sign < 0) {
        let qty = m.row.qty(StockRecord::F.qty.name())?;
        let Some(batch) = m.row.dim(StockRecord::F.batch.name()) else {
            continue;
        };
        let batch = Id::parse(batch)?;
        let pools = match batches.get(&batch) {
            Some(pools) => *pools,
            None => {
                let (pools, _) = AverageParts::pools_of(ctx, port, &batch, item)?;
                batches.insert(batch, pools);
                pools
            }
        };
        let cost = m.row.amount(StockRecord::F.amount.name())?;
        receive(issued.entry(m.recorder_id).or_default(), pools, (qty, cost));
    }
    Ok(issued
        .into_iter()
        .map(|(document, parts)| (document, all_of(&parts)))
        .collect())
}

fn receive(parts: &mut StockParts, pools: ReceiptPools, (qty, cost): (Qty, Amount)) {
    for (pool, qty, cost) in pools.split(qty, cost) {
        parts.receive(pool, qty, cost);
    }
}

/// All the goods of `parts` as taken.
fn all_of(parts: &StockParts) -> Taken {
    Taken {
        pools: parts.pools().to_vec(),
        short: Qty::ZERO,
    }
}
