//! The provider of the port `module_sdk_ledger::ports::GoodsPapers` for the shops at sale prices:
//! their goods are on 282 «Товари в торгівлі», outside the register `stock`, so an entrepreneur's
//! «Облік товарних запасів» (Порядок № 496) takes their movements from the ledger at cost. The
//! markup (285) and a markdown (946) are revaluations of the goods in the shop, neither a receipt
//! nor a disposal (Порядок № 496, розд. II п. 3). A regrading offset puts goods in the place of
//! others on 282 at sale prices, so its markup is taken off here (розд. I п. 2: «за ціною
//! придбання»).

use module_sdk_ledger::acc;
use module_sdk_ledger::gl::{EntryQuery, StoredGlEntry};
use module_sdk_ledger::ports::{GoodsPaper, GoodsPapers, ShopMove};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use crate::documents::retail_regrading_offset::{RETAIL_REGRADING_OFFSET, offset_at_cost};

/// [`GoodsPapers`] over the entries of 282.
pub struct ShopGoods;

impl GoodsPapers for ShopGoods {
    fn paper(&self, _: &dyn PostingReads, _: &Document) -> Result<Option<GoodsPaper>> {
        Ok(None)
    }

    fn shop_moves(&self, ctx: &dyn PostingReads, org: &Id, to: Date) -> Result<Vec<ShopMove>> {
        let entries = ctx.gl_entries(&EntryQuery {
            org: Some(*org),
            to: Some(to),
            account: Some(acc::GOODS_IN_RETAIL.code().into()),
            ..Default::default()
        })?;
        let mut out = Vec::new();
        for e in &entries {
            out.extend(moves_of(ctx, e)?);
        }
        // The opening balance enters 282 at sale prices against 00, and the markup of it apart.
        for e in ctx.gl_entries(&EntryQuery {
            org: Some(*org),
            to: Some(to),
            dr: Some(acc::OPENING_BALANCES.code().into()),
            cr: Some(acc::TRADE_MARKUP.code().into()),
            ..Default::default()
        })? {
            let [warehouse, item, _] = e.entry.cr_sub.clone();
            let markup = -e.entry.amount;
            out.push(shop_move(
                &e,
                &[item, warehouse, None],
                markup,
                e.entry.dr.as_str(),
            )?);
        }
        Ok(out)
    }
}

/// The movements of the goods in an entry of 282, on each of its sides; a revaluation has none.
fn moves_of(ctx: &dyn PostingReads, e: &StoredGlEntry) -> Result<Vec<ShopMove>> {
    let g = &e.entry;
    if is_revaluation(g.dr.as_str()) || is_revaluation(g.cr.as_str()) {
        return Ok(Vec::new());
    }
    let into = g.dr.starts_with(acc::GOODS_IN_RETAIL.code());
    let out_of = g.cr.starts_with(acc::GOODS_IN_RETAIL.code());
    let cost = if into && out_of {
        between_goods(ctx, e)?
    } else {
        g.amount
    };
    let mut moves = Vec::new();
    if into {
        moves.push(shop_move(e, &g.dr_sub, cost, g.cr.as_str())?);
    }
    if out_of {
        moves.push(shop_move(e, &g.cr_sub, -cost, g.dr.as_str())?);
    }
    Ok(moves)
}

/// The cost of an entry between two goods or two shops on 282. A regrading offset books it at sale
/// prices, any other document at cost.
fn between_goods(ctx: &dyn PostingReads, e: &StoredGlEntry) -> Result<Amount> {
    let amount = e.entry.amount;
    let is_offset =
        ctx.document_type_of(&e.recorder_id)?.as_deref() == Some(RETAIL_REGRADING_OFFSET);
    let Some(missing) = sub_id(&e.entry.cr_sub, 0)?.filter(|_| is_offset) else {
        return Ok(amount);
    };
    offset_at_cost(
        ctx,
        &ctx.document(&e.recorder_id)?,
        Ref::new(missing),
        amount,
    )
}

/// The accounts opposite 282 in a revaluation: the markup and the markdown below cost.
fn is_revaluation(account: &str) -> bool {
    account.starts_with(acc::TRADE_MARKUP.code())
        || account.starts_with(acc::INVENTORY_IMPAIRMENT.code())
}

/// A side of 282 (subconto: the item, the warehouse of the shop).
fn shop_move(
    e: &StoredGlEntry,
    sub: &[Option<String>; 3],
    cost: Amount,
    opposite: &str,
) -> Result<ShopMove> {
    Ok(ShopMove {
        recorder: e.recorder_id,
        moment: e.moment,
        warehouse: sub_id(sub, 1)?.map(Ref::new),
        item: sub_id(sub, 0)?.map(Ref::new),
        cost,
        opening: opposite.starts_with(acc::OPENING_BALANCES.code()),
    })
}

/// The object in a slot of the subconto of 282.
fn sub_id(sub: &[Option<String>; 3], slot: usize) -> Result<Option<Id>> {
    sub[slot]
        .as_deref()
        .map(Id::parse)
        .transpose()
        .map_err(|e| Error::internal(format!("аналітика рахунку 282: {e}")))
}

/// Provides the port.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn GoodsPapers>(ShopGoods);
}
