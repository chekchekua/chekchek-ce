//! The part of the step `fop.lease_depreciation` for a change of the method of valuing the issues
//! to the average cost ([`crate::queries::method_change`]): the receipts that were not paid for in
//! full on the day of the change. The law does not say what their later payment covers, so the
//! accountant is told what the program does.

use module_sdk_ledger::format;
use module_sdk_ledger::kernel::format_date_ua;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::domain::payment_matching::{Event, share};
use crate::model::status::Timeline;
use crate::queries::customer_deals::general_on;
use crate::queries::goods_movements::Goods;
use crate::queries::method_change::MethodChanges;
use crate::queries::supplier_deals::{SupplierDeal, deals};
use crate::rules::notices::FopNotice;

/// The receipts named one by one.
const NAMED: usize = 5;

/// The notices of the changes of the month.
pub(super) fn unpaid(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    period: Period,
) -> Result<Vec<Notice>> {
    let changes = MethodChanges::of(ctx, org)?;
    let mut out = Vec::new();
    for day in changes.days_in(period) {
        if !general_on(timeline, day) {
            continue;
        }
        let receipts = receipts(ctx, org, &changes, day)?;
        if !receipts.is_empty() {
            out.push(notice(ctx, day, &receipts)?);
        }
    }
    Ok(out)
}

/// The receipts before the day with the cost of their goods that is not paid for, of the items
/// whose method changed on it.
fn receipts(
    ctx: &ReadCtx<'_>,
    org: &Id,
    changes: &MethodChanges<'_, '_>,
    day: Date,
) -> Result<Vec<(Id, Amount)>> {
    let before = MomentBound::Before(Moment::start_of(day));
    let mut goods = Goods::of(ctx, org);
    let mut out = Vec::new();
    for key in deals(ctx, org, Some(before))? {
        let deal = SupplierDeal::load(ctx, org, key, Some(before))?;
        for debt in &deal.matching.unpaid {
            let Event::Receipt(parts) = &deal.events[debt.receipt].1 else {
                continue;
            };
            let recorder = deal.steps[debt.receipt].at.recorder_id;
            let mut cost = Amount::ZERO;
            for (lot, whole) in goods.received(&recorder)? {
                if lot.batch.is_some() && changes.averaged_on(lot.item, day)? {
                    cost += share(whole, debt.amount, parts[debt.part].amount);
                }
            }
            if cost.is_positive() {
                out.push((recorder, cost));
            }
        }
    }
    Ok(out)
}

fn notice(ctx: &ReadCtx<'_>, day: Date, receipts: &[(Id, Amount)]) -> Result<Notice> {
    let mut names = Vec::new();
    for (receipt, cost) in receipts.iter().take(NAMED) {
        let doc = ctx.document(receipt)?;
        names.push(format!(
            "№ {} від {} — {} грн",
            doc.number,
            format_date_ua(doc.date),
            format::amount(*cost)
        ));
    }
    if receipts.len() > names.len() {
        let whole: Amount = receipts.iter().map(|(_, cost)| *cost).sum();
        names.push(format!(
            "і ще {}, разом {} грн",
            receipts.len() - names.len(),
            format::amount(whole)
        ));
    }
    let mut out = Notice::new(
        FopNotice::GoodsUnpaidAtMethodChange,
        format!(
            "З {} вибуття оцінюється за середньозваженою собівартістю, а надходження до цієї дати оплачено не повністю: {}. Їх пізнішу оплату програма спершу віднесе на товар, проданий до цієї дати, а решту поділить між товарами за залишком надходження на цю дату. Це правило програми: закон такого випадку не описує",
            format_date_ua(day),
            names.join("; ")
        ),
    );
    if let [(receipt, _)] = receipts {
        out = out.link(Link::Document { id: *receipt });
    }
    Ok(out)
}
