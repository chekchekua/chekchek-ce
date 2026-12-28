//! Posting of «Продаж товарів комітента» (see the documentation of the type).

use module_sdk_ledger::acc;
use module_sdk_ledger::kernel::{CurAmount, MomentBound, Valued};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::VatDirection;
use module_sdk_ledger::settlements::{
    Deal, SettlementAccounts, SettlementMove, Side, advance_offset_in, load_document_deal,
    offset_advance_valued,
};
use module_sdk_ledger::typed::{Account, FieldSet, Kind, Ref, TableSet};
use module_sdk_ledger::vat::attrs::{AdjustmentReason, VatEventAttrs};
use module_sdk_ledger::vat::{Kind643, VatEvent, VatRates, balance_kind, liability};

use super::{GoodsSaleHeader, GoodsSaleTables, sale_prices};
use crate::documents::codes::GoodsSale;
use crate::documents::committent::{Committent, Sold, not_enough};
use crate::documents::common::{
    PRICE_INCREASE_EVENT, PricedLine, Prices, RETURN, SHIPMENT, by_rate, priced_lines, rate_code,
};
use crate::documents::held_stock::{Held, HeldStock};

pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let sale = Sale::read(ctx, doc)?;
    let mut set = MovementSet::new();

    sale.revenue(&mut set)?;
    sale.buyer_debt(&mut set)?;
    sale.committent_debt(&mut set);
    sale.goods_issued(&mut set)?;
    sale.supply_event(&mut set);

    Ok(set)
}

/// A sale with its rows valued.
struct Sale<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    /// The buyer and its contract.
    deal: Deal,
    committent: Committent,
    rates: VatRates,
    /// The rows; one whose base is our fee has no rate and no VAT (п. 189.3 ПКУ).
    lines: Vec<PricedLine>,
}

impl<'a, 'c> Sale<'a, 'c> {
    fn read(ctx: &'a PostingCtx<'c>, doc: &'a Document) -> Result<Self> {
        let h = GoodsSaleHeader::read(&doc.header)?;
        let goods = GoodsSaleTables::read(&doc.tables)?.goods;
        let committent =
            Committent::on(ctx, &doc.org, doc.date, h.committent, h.committent_contract)?;
        let rates = VatRates::on(ctx, doc.date)?;
        let prices = sale_prices(ctx, doc)?;
        let mut lines = priced_lines(ctx, &rates, prices, &goods)?;
        for (line, row) in lines.iter_mut().zip(&goods) {
            if committent.fee_is_the_base(row.used) {
                // The buyer pays the price as it is.
                line.gross = row.amounts.amount;
                line.vat = Amount::ZERO;
                line.rate = None;
            }
        }
        Ok(Sale {
            ctx,
            doc,
            deal: load_document_deal(ctx, doc, Side::Customer)?,
            committent,
            rates,
            lines,
        })
    }

    fn total(&self) -> Amount {
        self.lines.iter().map(|l| l.gross).sum()
    }

    fn vat_total(&self) -> Amount {
        self.lines.iter().map(|l| l.vat).sum()
    }

    /// The revenue of every row and its VAT: the part of an advance that was the first event closes
    /// 643, the rest is the liability of the shipment (п. 187.1 ПКУ).
    fn revenue(&self, set: &mut MovementSet) -> Result<()> {
        let chart = self.ctx.chart()?;
        let accounts = SettlementAccounts::from_policy(&self.ctx.policy()?)?;
        let receivable = Account::parse(
            accounts.customer_account(self.deal.foreign_accounts()),
            &chart,
        )?;

        let covered = self.covered_vat()?;
        let advance = balance_kind::subs(
            self.deal.counterparty,
            self.deal.contract,
            &balance_kind::kind_id(self.ctx, Kind643::Advance)?,
        );
        let tax = liability::vat_tax_id(self.ctx)?;
        for (l, covered) in self.lines.iter().zip(covered) {
            set.entry(
                GlEntry::between(receivable.clone(), acc::REVENUE_GOODS.account(), l.gross)
                    .dr_subs(self.deal.parties())
                    .cr_subs([l.item.id()])
                    .content(format!("Продаж товарів комітента, {}", self.doc.number))
                    .line(l.line_no()),
            );
            if l.vat.is_zero() {
                continue;
            }
            let vat = GlEntry::between(
                acc::REVENUE_GOODS.account(),
                acc::TAX_LIABILITIES.account(),
                l.vat,
            )
            .dr_subs([l.item.id()])
            .cr_subs(&advance)
            .content(format!("Податкові зобов'язання з ПДВ, {}", self.doc.number))
            .line(l.line_no());
            for e in liability::supply(vat, covered, tax.as_deref()) {
                set.entry(e);
            }
        }
        Ok(())
    }

    /// The VAT of every row that an advance of the buyer, the first event, has charged already.
    fn covered_vat(&self) -> Result<Vec<Amount>> {
        let taxed: Amount = self
            .lines
            .iter()
            .filter(|l| l.rate.is_some())
            .map(|l| l.gross)
            .sum();
        let not_covered = liability::first_event_part(
            self.ctx,
            &self.doc.org,
            (
                &self.deal.counterparty,
                &self.deal.contract,
                module_sdk_ledger::settlements::invoice_key(
                    self.ctx,
                    self.doc,
                    Ref::new(self.deal.counterparty),
                )?,
            ),
            MomentBound::Before(self.doc.moment()),
            taxed,
        )?;
        let lines: Vec<(&str, Amount, Amount)> = self
            .lines
            .iter()
            .map(|l| {
                let gross = if l.rate.is_some() {
                    l.gross
                } else {
                    Amount::ZERO
                };
                (rate_code(l.rate), gross, l.vat)
            })
            .collect();
        liability::covered_by_advance_lines(
            &self.rates,
            &lines,
            CurAmount::uah(taxed - not_covered),
            CurAmount::uah(taxed),
        )
    }

    /// The debt of the buyer, less its advance.
    fn buyer_debt(&self, set: &mut MovementSet) -> Result<()> {
        let total = self.total();
        let accounts = SettlementAccounts::from_policy(&self.ctx.policy()?)?;
        let balance = module_sdk_ledger::settlements::balance(
            self.ctx,
            Ref::new(self.deal.counterparty),
            Ref::new(self.deal.contract),
            Side::Customer,
        )?;
        if let Some(e) = offset_advance_valued(
            Side::Customer,
            &accounts,
            &self.deal,
            advance_offset_in(balance, CurAmount::uah(total))?,
            format!("Залік авансу покупця, {}", self.doc.number),
        ) {
            set.entry(e);
        }
        set.movement(
            SettlementMove::of(&self.deal, Side::Customer)
                .sign(1)
                .valued(Valued::in_uah(total))
                .vat(self.vat_total())
                .movement(),
        );
        Ok(())
    }

    /// What we owe the committent for the goods sold: the proceeds without our VAT, and the VAT of
    /// a committent whose tax invoice gives us the credit (НП(С)БО 15 п. 6.2).
    fn committent_debt(&self, set: &mut MovementSet) {
        let parties = self.committent.parties();
        for l in &self.lines {
            set.entry(
                GlEntry::between(
                    acc::REVENUE_DEDUCTIONS.account(),
                    acc::OTHER_CREDITORS.account(),
                    l.net(),
                )
                .dr_subs([l.item.id()])
                .cr_subs(parties)
                .content(format!(
                    "Виручка, що належить комітентові, {}",
                    self.doc.number
                ))
                .line(l.line_no()),
            );
            let gives_credit = self.committent.gives_credit();
            if gives_credit && !l.vat.is_zero() {
                set.entry(
                    GlEntry::between(
                        acc::TAX_CREDIT.account(),
                        acc::OTHER_CREDITORS.account(),
                        l.vat,
                    )
                    .dr_subs(parties)
                    .cr_subs(parties)
                    .content(format!(
                        "ПДВ комітента в ціні проданих товарів, {}",
                        self.doc.number
                    ))
                    .line(l.line_no()),
                );
            }
            let sold = Sold {
                qty: l.qty,
                amount: l.gross,
                withheld_vat: if gives_credit { Amount::ZERO } else { l.vat },
            };
            set.movement(sold.movement(self.committent.owner, l.item, 1));
        }
    }

    /// Writes the goods off 024, and the change of the compensation of the committent's supply when
    /// they are sold at another price (п. 192.1 ПКУ).
    fn goods_issued(&self, set: &mut MovementSet) -> Result<()> {
        let owner = self.committent.owner;
        let mut held = HeldStock::before(self.ctx, self.doc, Held::Goods, owner);
        let mut messages = Vec::new();
        let (mut dearer, mut cheaper) = (Vec::new(), Vec::new());

        for l in &self.lines {
            let left = held.qty(l.item)?;
            if l.qty > left {
                messages.push(not_enough(
                    self.ctx,
                    GoodsSaleTables::F.goods,
                    l.index,
                    l.item,
                    (l.qty, left),
                )?);
                continue;
            }
            let value = held.take(l.item, l.qty)?;
            set.entry(
                owner
                    .released(Held::Goods, l.item, l.qty, value)
                    .content(format!("Продано товари комітента, {}", self.doc.number))
                    .line(l.line_no()),
            );
            let change = l.gross - value;
            let vat = Prices::vat_in(&self.rates, change.abs(), l.rate);
            let target = if change.is_positive() {
                &mut dearer
            } else {
                &mut cheaper
            };
            target.push((l.rate, change.abs(), vat));
        }
        if !messages.is_empty() {
            return Err(Error::Validation { messages });
        }

        for (event, changes) in [(PRICE_INCREASE_EVENT, dearer), (RETURN, cheaper)] {
            self.committent.supply_event(
                set,
                &self.rates,
                (event, Some(AdjustmentReason::Price)),
                GoodsSale::CODE,
                changes,
            );
        }
        Ok(())
    }

    /// The first event of our supply to the buyer.
    fn supply_event(&self, set: &mut MovementSet) {
        if !self.committent.we_pay_vat {
            return;
        }
        for (rate, gross, vat) in by_rate(&self.lines) {
            // A row whose base is our fee supplies nothing taxed to the buyer.
            if rate.is_none() {
                continue;
            }
            set.movement(
                VatEvent::new(VatDirection::Out.code(), SHIPMENT)
                    .party(self.deal.counterparty, self.deal.contract)
                    .amounts(gross, vat)
                    .rate(&self.rates, rate_code(rate))
                    .attrs(VatEventAttrs {
                        vat_rate: rate,
                        doc_type: Some(GoodsSale::CODE.to_string()),
                        ..Default::default()
                    })
                    .movement(),
            );
        }
    }
}
