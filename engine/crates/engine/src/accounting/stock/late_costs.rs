//! The costs of the purchase of goods already sold: a customs broker or a delivery entered after
//! the sale for the batch the goods came from («Додаткові витрати на придбання», «Ручна операція»
//! with its «Партія»). The calculator «Частка ТЗВ вибулих запасів» books their share on the account
//! of the sale on behalf of the document of the costs (НП(С)БО 9 п. 9), so the rows of the sale do
//! not have it.
//!
//! A customer return reverses the cost of the sale (МР № 2, додаток 3, розд. 1, ряд. 4) as it is
//! booked at the moment of the return, so it also takes its share of these costs ([`late_costs`]).
//! What is entered later than the return corrects only the sale. A return of a month closed before
//! the update that brought this rule keeps its cost ([`RETURN_LATE_COSTS`]).

use std::collections::BTreeMap;

use chrono::NaiveDate;
use kernel::{Amount, Id, Moment};

use super::batch_split::{BatchCostLine, Lies, cost_parts};
use super::register::{STOCK, StockRecord};
use crate::accounting::docs::transport_costs::{CODE, source_types};
use crate::ctx::ReadCtx;
use crate::document::{DocFilter, Document};
use crate::error::Result;
use crate::kinds::Item;
use crate::platform::document::stored_id;
use crate::platform::ledger::attrs::Attr;
use crate::posting::BoundedReads;
use crate::register_side::RegisterAccounts;
use crate::registers::StoredMovement;
use crate::rule_start::{ChangedRule, GivenIn, fixed_through};
use crate::typed::{AnyDocRef, Ref};

/// A customer return takes its share of the purchase costs entered between the sale and the return.
/// Formerly it took only the share of what the sale itself had written off.
pub const RETURN_LATE_COSTS: ChangedRule = ChangedRule {
    code: "inventory.return_late_costs",
    change: "повернення від покупця бере свою частку витрат на придбання, внесених між продажем і поверненням",
    given_in: &[GivenIn::Result],
};

/// The attribute of a movement that takes the share of the costs of a batch out of the stock: how
/// much of it belongs to the goods of each sale.
#[derive(
    Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(transparent)]
pub struct SoldShare(pub BTreeMap<Id, Amount>);

impl Attr for SoldShare {
    const KEY: &'static str = "soldShare";
}

/// The purchase costs of `item` that were booked before `before` on the goods `sale` had already
/// sold. Zero if a return of that moment follows the former rule ([`RETURN_LATE_COSTS`]).
pub fn late_costs(
    ctx: &dyn BoundedReads,
    sale: AnyDocRef,
    item: Ref<Item>,
    before: Moment,
) -> Result<Amount> {
    let ctx = crate::posting::bounded_read_ctx(ctx);
    let Some(sold) = ctx.document_opt(&sale.id())? else {
        return Ok(Amount::ZERO);
    };
    let docs = ctx.all_document_heads(&DocFilter {
        org: Some(sold.org),
        types: Some(source_types(ctx.app())),
        from: Some(sold.date),
        to: Some(before.date),
        ..DocFilter::default()
    })?;
    if docs.is_empty() {
        return Ok(Amount::ZERO);
    }
    let fixed = fixed_through(ctx, &sold.org, &RETURN_LATE_COSTS)?;
    if fixed.is_some_and(|last| before.date <= last) {
        return Ok(Amount::ZERO);
    }

    let mut total = Amount::ZERO;
    for doc in docs.iter().filter(|d| d.moment() < before) {
        total += of_document(ctx, doc, sale, item, fixed)?;
    }
    Ok(total)
}

/// Whether `org` has a document that enters costs of batches on `date` or later, posted or not.
pub fn entered_from(ctx: &ReadCtx<'_>, org: &Id, date: NaiveDate) -> Result<bool> {
    let docs = ctx.all_document_heads(&DocFilter {
        org: Some(*org),
        types: Some(source_types(ctx.app())),
        from: Some(date),
        include_deleted: Some(true),
        ..DocFilter::default()
    })?;
    Ok(!docs.is_empty())
}

/// The part of the costs of `doc` that belongs to the units of `item` sold by `sale`.
fn of_document(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    sale: AnyDocRef,
    item: Ref<Item>,
    fixed: Option<NaiveDate>,
) -> Result<Amount> {
    let of_item = item.to_string();
    let moves: Vec<StoredMovement> = ctx
        .recorder_movements(&doc.id)?
        .into_iter()
        .filter(|m| {
            m.register == STOCK && m.row.dim(StockRecord::F.item.name()) == Some(of_item.as_str())
        })
        .collect();
    let mut marked = false;
    let mut total = Amount::ZERO;
    for m in moves.iter().filter(|m| m.source == CODE) {
        if let Some(SoldShare(shares)) = m.attr()? {
            marked = true;
            total += shares.get(&sale.id()).copied().into_iter().sum::<Amount>();
        }
    }
    // The movements of a month closed before the update do not name the sales. The books of such a
    // month do not change, so the split computed from them is the one that was booked.
    if marked || fixed.is_none_or(|last| doc.date > last) {
        return Ok(total);
    }
    split_again(ctx, doc, sale, &moves)
}

/// The same part computed from the amounts that `doc` typed for the batches.
fn split_again(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    sale: AnyDocRef,
    moves: &[StoredMovement],
) -> Result<Amount> {
    let f = StockRecord::F;
    let accounts = RegisterAccounts::load(ctx, &doc.org, doc.date)?;
    let mut total = Amount::ZERO;
    for m in moves.iter().filter(|m| m.source == "primary") {
        if !m.row.qty(f.qty.name())?.is_zero() {
            continue;
        }
        let (Some(batch), Some(warehouse), Some(item)) = (
            stored_id(m.row.dim(f.batch.name()), "партія регістру запасів")?,
            m.row.ref_id(f.warehouse)?,
            m.row.ref_id(f.item)?,
        ) else {
            continue;
        };
        let amount = m.row.amount(f.amount.name())?;
        let line = BatchCostLine {
            batch,
            warehouse,
            item,
            stock: String::new(),
            subs: [None, None, None],
            amount: if m.sign < 0 { -amount } else { amount },
            content: None,
        };
        for part in cost_parts(ctx, doc, &accounts, &line)?
            .into_iter()
            .flatten()
        {
            if let Lies::Sales { sales, .. } = part {
                total += sales.get(&sale.id()).copied().into_iter().sum::<Amount>();
            }
        }
    }
    Ok(total)
}
