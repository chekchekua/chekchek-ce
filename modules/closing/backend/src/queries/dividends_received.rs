//! The dividends a parent company received: the offset of the advance payment of the profit tax on
//! the dividends it pays (ПКУ пп. 57.1-1.3 абз. 2; lines 2 and 3 of the appendix АВ).
//!
//! «Авансовий внесок … не справляється у разі виплати дивідендів … на користь власників
//! корпоративних прав материнської компанії, що сплачуються в межах сум доходів такої компанії,
//! отриманих у вигляді дивідендів від інших осіб», and the parent company keeps the received and
//! the paid dividends «наростаючим підсумком». So the received dividends above the paid ones of a
//! year are carried to the next one. The form calls line 3 the excess «у попередньому звітному
//! (податковому) році»: the excess at its end, counted cumulatively (перевірити — the order names
//! no cumulative count, the code does).
//!
//! Received is what came in money: the debit of 30, 31, 33 with the cash flow item of line 3220
//! «Надходження від отриманих дивідендів» of form № 3, or without an item from 731 «Дивіденди
//! одержані». Dividends accrued on 373 and not received yet give no offset.

use chrono::Datelike;
use std::collections::{BTreeMap, HashMap};

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::CashFlowItemData;
use module_sdk_ledger::kinds::CashFlowItem;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;

use crate::model::changed_rules::DIVIDENDS_RECEIVED_OFFSET;
use crate::queries::services_cost::beginning;

/// The line of the dividends received of form № 3 (НП(С)БО 1).
const DIVIDENDS_LINE: &str = "3220";

/// The received dividends that cover the dividends paid in a year.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DividendOffset {
    /// Received from 1 January (line 2 АВ).
    pub received: Amount,
    /// The excess of the received dividends over the paid ones at the end of the previous year
    /// (line 3 АВ).
    pub carried: Amount,
}

impl DividendOffset {
    /// Lines 2 and 3 together.
    pub fn total(&self) -> Amount {
        self.received + self.carried
    }
}

/// The offset of `org` from the start of the year of `to` through `to`. None through the last day
/// closed or filed by an earlier release ([`DIVIDENDS_RECEIVED_OFFSET`]): its payments, its closing
/// and its return keep their advance.
pub fn dividend_offset(ctx: &dyn PostingReads, org: &Id, to: Date) -> Result<DividendOffset> {
    if !module_sdk_ledger::rule_start::acts_on(ctx, org, &DIVIDENDS_RECEIVED_OFFSET, to)? {
        return Ok(DividendOffset {
            received: Amount::ZERO,
            carried: Amount::ZERO,
        });
    }
    let year = to.year();
    let mut received = received_by_year(ctx, org, to)?;
    let current = of_year(&received, year);
    received.remove(&year);
    if received.is_empty() {
        return Ok(DividendOffset {
            received: current,
            carried: Amount::ZERO,
        });
    }
    let mut paid: BTreeMap<i32, Amount> = BTreeMap::new();
    if let Some(port) = ctx.port::<dyn module_sdk_ledger::ports::DividendPayments>() {
        for p in port.payments(ctx, org, Date::MIN, to)? {
            if p.date.year() < year {
                *paid.entry(p.date.year()).or_insert(Amount::ZERO) += p.gross;
            }
        }
    }
    Ok(DividendOffset {
        received: current,
        carried: carried(&received, &paid),
    })
}

/// The cumulative excess of the received dividends over the paid ones after the listed years: an
/// excess of the paid ones of a year is taxed in that year and is not carried.
fn carried(received: &BTreeMap<i32, Amount>, paid: &BTreeMap<i32, Amount>) -> Amount {
    let years: std::collections::BTreeSet<i32> =
        received.keys().chain(paid.keys()).copied().collect();
    years.into_iter().fold(Amount::ZERO, |rest, y| {
        (rest + of_year(received, y) - of_year(paid, y)).max_of(Amount::ZERO)
    })
}

/// The amount of a year; a year without dividends is not listed.
fn of_year(by_year: &BTreeMap<i32, Amount>, year: i32) -> Amount {
    match by_year.get(&year) {
        Some(amount) => *amount,
        None => Amount::ZERO,
    }
}

/// The dividends received in money through `to`, by year.
fn received_by_year(ctx: &dyn PostingReads, org: &Id, to: Date) -> Result<BTreeMap<i32, Amount>> {
    let money = [
        acc::CASH.code(),
        acc::BANK_ACCOUNTS.code(),
        acc::OTHER_FUNDS.code(),
    ];
    let mut items: HashMap<String, Option<bool>> = HashMap::new();
    let mut out = BTreeMap::new();
    for account in money {
        let q = CorrQuery::new(account, beginning(), to)
            .by_subconto(3)
            .periodicity(Periodicity::Month);
        for row in ctx.corr_turnovers_by_subconto(org, &q)? {
            // Money moved between the own accounts is not received again.
            if row.dr.is_zero() || money.iter().any(|m| row.corr.starts_with(m)) {
                continue;
            }
            let Some(period) = row.period else { continue };
            let mut by_item = None;
            for id in row.sub.iter().flatten() {
                if by_item.is_none() {
                    by_item = match items.get(id) {
                        Some(known) => *known,
                        None => {
                            let of = is_dividends(ctx, id)?;
                            items.insert(id.clone(), of);
                            of
                        }
                    };
                }
            }
            let dividends =
                by_item.unwrap_or_else(|| row.corr.starts_with(acc::DIVIDENDS_RECEIVED.code()));
            if dividends {
                *out.entry(period.year()).or_insert(Amount::ZERO) += row.dr;
            }
        }
    }
    Ok(out)
}

/// Whether the subconto value is a cash flow item of the dividends received; `None`: it is not a
/// cash flow item, or an item without a line of form № 3.
fn is_dividends(ctx: &dyn PostingReads, id: &str) -> Result<Option<bool>> {
    let Ok(id) = Id::parse(id) else {
        return Ok(None);
    };
    let Some(card) = ctx
        .catalog_item_opt(&id)?
        .filter(|c| c.catalog_type == CashFlowItem::CODE)
    else {
        return Ok(None);
    };
    let line = card.data_draft::<CashFlowItemData>().strict()?.f3_line_in;
    Ok(line
        .filter(|l| !l.is_empty())
        .map(|line| line == DIVIDENDS_LINE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_excess_is_carried_cumulatively() {
        let a = |s: &str| -> Amount { s.parse().unwrap() };
        let received = BTreeMap::from([(2024, a("500000")), (2026, a("100000"))]);
        // 2024: 500 000 − 300 000 = 200 000; 2025: 200 000 − 250 000 — nothing left, the 50 000
        // above is taxed that year; 2026: 100 000 − 40 000 = 60 000
        let paid = BTreeMap::from([(2024, a("300000")), (2025, a("250000")), (2026, a("40000"))]);
        assert_eq!(carried(&received, &paid), a("60000"));
    }
}
