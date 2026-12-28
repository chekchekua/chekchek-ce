//! The minimum VAT base of returned goods (п. 188.1, 192.1 ПКУ): a return from a buyer reverses its
//! share of the minimum-base liabilities that the calculator `trade.min_base` booked on its sale
//! (Dt 643 Ct 949 and the `vat_events` event `MIN_BASE` with the sign −1). The rules and the
//! booking are the core service `module_sdk_ledger::vat::min_base`.

use std::collections::BTreeMap;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::vat::min_base::{
    comparison_base, line_liability, line_of as sale_line, row_prices,
};

use crate::documents::common::Line;

/// The entries Dt 643 Ct 949 and the events `MIN_BASE` with the sign −1 of the returned share
/// (the booking of the core service, `module_sdk_ledger::vat::min_base::book`).
pub(super) use module_sdk_ledger::vat::min_base::book;

/// The minimum-base liabilities of a sale that fall on the returned lines, by rate: the liability
/// of every line of the sale (its base against the purchase price, which is the cost written off
/// including the write-down to NRV it carried, or against the ordinary price, [`comparison_base`])
/// times the returned share of its quantity («(перевірити)» the position of the DPS).
pub(super) fn returned_min_base(
    ctx: &dyn PostingReads,
    sale: &Id,
    returned: &[Line],
) -> Result<module_sdk_ledger::vat::min_base::ByRate> {
    let mut by_rate = module_sdk_ledger::vat::min_base::ByRate::new();
    let Some(sale_doc) = ctx.document_opt(sale)? else {
        return Ok(by_rate);
    };
    let requests = ctx.recorder_costing_requests(sale)?;
    let rates = module_sdk_ledger::vat::VatRates::on(ctx, sale_doc.date)?;
    let prices = row_prices(ctx, sale, &requests)?;
    let mut left: BTreeMap<Id, Qty> = BTreeMap::new();
    for l in returned {
        *left.entry(l.item).or_insert(Qty::ZERO) += l.qty;
    }
    for r in requests {
        let Some(line) = sale_line(&r.request)? else {
            continue;
        };
        let goods = r.request.row_goods()?;
        let Some(back) = left.get_mut(&goods.item) else {
            continue;
        };
        let qty = goods.qty;
        let take = back.min_of(qty);
        if !take.is_positive() || !qty.is_positive() {
            continue;
        }
        *back -= take;
        let Some(cost) = prices.get(&goods.line) else {
            continue;
        };
        let Some(card) = ctx.catalog_item_opt(&goods.item)? else {
            continue;
        };
        let Some(compare) = comparison_base(&card, qty, *cost, sale_doc.date)? else {
            continue;
        };
        if let Some((base, vat)) = line_liability(&rates, &line, compare) {
            let share = |a: Amount| take.share_of(qty, a);
            let e = by_rate
                .entry(line.rate)
                .or_insert((Amount::ZERO, Amount::ZERO));
            e.0 += share(base);
            e.1 += share(vat);
        }
    }
    Ok(by_rate)
}
