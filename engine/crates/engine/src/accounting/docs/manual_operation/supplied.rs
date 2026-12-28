//! A supply that a «Ручна операція» books against a buyer's advance: Дт 681 Кт 69 (or 70) for the
//! income and Дт 681 Кт 643 for the VAT of the advance under the same contract, as when the income
//! of a paid subscription is deferred (Інструкція № 291, рахунки 69, 681, 643).
//!
//! The advance was the first event of the supply (п. 187.1 «а» ПКУ), so these rows make no tax
//! invoice. They close the advance: the settlements lose its VAT together with its amount, and the
//! event `SHIPMENT` tells the first event of the contract that the advance is supplied. Without it
//! the control of 643 would wait for the VAT of an advance that is no longer there, and the next
//! supply under the contract would be taken as paid by it and get no tax invoice.
//!
//! The rows are read as a supply only when their VAT is the VAT of their amount at the rates of the
//! advance. Otherwise nothing is told, and the control of 643 names the difference.

use std::collections::BTreeMap;

use kernel::Amount;

use super::advance::{Regime, SideVat, buyer_deal, refunded_by_rate, regime};
use super::{EntryLineDraft, EntrySide};
use crate::acc;
use crate::accounting::registers::vat_events::VatEventKind;
use crate::accounting::settlements::{BuyerDeal, SettlementAccounts, Side, contract_side};
use crate::accounting::vat::payment::RatePart;
use crate::accounting::vat::{VatEvent, VatRates, liability};
use crate::document::{Document, MovementSet};
use crate::error::Result;
use crate::fields::Row;
use crate::posting::PostingCtx;
use crate::register_side::RegisterAccounts;

/// What the operation supplies against the advance of one contract.
#[derive(Debug, Clone)]
pub struct Supplied {
    deal: BuyerDeal,
    /// The rows of the VAT (Дт 681 Кт 643) with their amounts, signed.
    vat_rows: Vec<(usize, Amount)>,
    /// The supply by rate, positive.
    parts: Vec<RatePart>,
    /// The rows reverse a supply (red storno).
    reversed: bool,
}

impl Supplied {
    /// The VAT that the settlements of the row `line` lose with the advance.
    pub fn side_vat(&self, line: usize) -> Option<SideVat> {
        let (_, vat) = self.vat_rows.iter().find(|(i, _)| *i == line)?;
        Some(SideVat {
            move_kind: None,
            vat: vat.abs(),
            first_event: vat.abs(),
        })
    }
}

/// The rows of one contract, as they are gathered.
#[derive(Default)]
struct Rows {
    gross: Amount,
    vat: Vec<(usize, Amount)>,
}

/// The supplies of the operation against advances, by contract.
pub fn supplies(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    accounts: &RegisterAccounts,
    lines: &[(&Row, EntryLineDraft)],
) -> Result<Vec<Supplied>> {
    let mut out = Vec::new();
    for (deal, rows) in rows_by_deal(ctx, accounts, lines)? {
        let vat: Amount = rows.vat.iter().map(|(_, vat)| *vat).sum();
        if vat.is_zero()
            || vat.is_negative() != rows.gross.is_negative()
            || regime(ctx, &doc.org, doc.date, deal)? != Regime::WithVat
        {
            continue;
        }
        let rates = VatRates::on(ctx, doc.date)?;
        let parts = refunded_by_rate(ctx, &rates, doc, deal, rows.gross.abs())?;
        if let Some(parts) = with_vat(parts, vat.abs()) {
            out.push(Supplied {
                deal,
                vat_rows: rows.vat,
                parts,
                reversed: vat.is_negative(),
            });
        }
    }
    Ok(out)
}

/// The rows that close an advance by its income and by its VAT.
fn rows_by_deal(
    ctx: &PostingCtx<'_>,
    accounts: &RegisterAccounts,
    lines: &[(&Row, EntryLineDraft)],
) -> Result<BTreeMap<BuyerDeal, Rows>> {
    use crate::accounting::policy::PostingPolicyExt;
    let settlement = SettlementAccounts::from_policy(&ctx.policy()?)?;
    let advance = settlement.advance(Side::Customer);
    let income = [acc::DEFERRED_INCOME.code(), acc::SALES_REVENUE.code()];

    let mut out: BTreeMap<BuyerDeal, Rows> = BTreeMap::new();
    for (i, (_, line)) in lines.iter().enumerate() {
        let (dr, cr) = (EntrySide::Dr.account(line), EntrySide::Cr.account(line));
        let Some(amount) = line.amount.filter(|a| !a.is_zero()) else {
            continue;
        };
        if dr != advance {
            continue;
        }
        let Some(from) = contract_side(ctx, accounts, dr, &EntrySide::Dr.subs(line))? else {
            continue;
        };
        let deal = buyer_deal(&from);
        let of_advance = accounts.chart.is_under(cr, liability::ADVANCE_VAT)
            && same_party(&EntrySide::Cr.subs(line), deal);
        if of_advance {
            out.entry(deal).or_default().vat.push((i, amount));
        }
        if of_advance || income.iter().any(|a| accounts.chart.is_under(cr, a)) {
            out.entry(deal).or_default().gross += amount;
        }
    }
    Ok(out)
}

/// Whether a side of 643 names the contract of the advance.
fn same_party(subs: &[Option<String>; 3], deal: BuyerDeal) -> bool {
    subs[0].as_deref() == Some(deal.counterparty.to_string().as_str())
        && subs[1].as_deref() == Some(deal.contract.to_string().as_str())
}

/// The most the entered VAT of one rate may differ from the computed one: the kopeck of its
/// rounding.
fn rounding() -> Amount {
    Amount::from_scaled(1)
}

/// The parts with the VAT the accountant entered: it differs from the computed one by the rounding
/// only ([`rounding`] for a part). `None` when it is another VAT.
fn with_vat(mut parts: Vec<RatePart>, entered: Amount) -> Option<Vec<RatePart>> {
    let computed: Amount = parts.iter().map(|p| p.vat).sum();
    let difference = entered - computed;
    let allowed: Amount = parts.iter().map(|_| rounding()).sum();
    if difference.abs() > allowed {
        return None;
    }
    let largest = parts.iter_mut().max_by_key(|p| p.vat)?;
    largest.vat += difference;
    Some(parts)
}

/// The first events of the supplies, into `set`.
pub fn post(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    supplies: &[Supplied],
    set: &mut MovementSet,
) -> Result<()> {
    if supplies.is_empty() {
        return Ok(());
    }
    let rates = VatRates::on(ctx, doc.date)?;
    for s in supplies {
        for p in &s.parts {
            set.movement(
                VatEvent::out(VatEventKind::Shipment.code())
                    .sign(if s.reversed { -1 } else { 1 })
                    .party(s.deal.counterparty.id(), s.deal.contract.id())
                    .amounts(p.gross, p.vat)
                    .rate(&rates, &p.rate)
                    .movement(),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amount(text: &str) -> Amount {
        text.parse().unwrap()
    }

    fn part(rate: &str, gross: &str, vat: &str) -> RatePart {
        RatePart {
            rate: rate.into(),
            gross: amount(gross),
            vat: amount(vat),
        }
    }

    #[test]
    fn the_entered_vat_replaces_the_computed_one_within_the_rounding() {
        let parts = vec![part("20", "100.01", "16.67"), part("7", "10.70", "0.70")];
        let entered = with_vat(parts, amount("17.36")).unwrap();
        assert_eq!(entered[0].vat, amount("16.66"));
        assert_eq!(entered[1].vat, amount("0.70"));
    }

    #[test]
    fn another_vat_is_no_supply_of_the_advance() {
        // Дт 681 Кт 643 14 000,00 without the row of the income: 14 000 / 6 = 2 333,33
        let parts = vec![part("20", "14000", "2333.33")];
        assert!(with_vat(parts, amount("14000")).is_none());
    }
}
