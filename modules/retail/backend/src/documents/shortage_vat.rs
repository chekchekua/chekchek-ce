//! The VAT of a conditional supply on a shortage (п. 198.5 «г» ПКУ), shared by the write-off and the
//! offset of regrading: its base, the entry of each row and the events of the consolidated tax
//! invoice of type 13.
//!
//! **Base** ([`ShortageGoods`]): «вартість їх придбання» (п. 189.1 ПКУ) of the goods «придбаних з
//! податком на додану вартість» (абз. 1 п. 198.5), by the parts of the store's stock. The cost
//! written off comes from the average markup percentage (П(С)БО 9 п. 22), which is not what the
//! goods were bought for. A store that keeps its goods by the sum does not know what is missing: the
//! cost written off is then the only measure of the base. Through the day the former rule is fixed to
//! ([`SHORTAGE_VAT_BY_PURCHASE_COST`]), it is the measure in every store.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::kinds::{ExpenseItem, Item, Warehouse};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::{ChangedRule, GivenIn, acts_on};
use module_sdk_ledger::stock::vat_parts::Taken;
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::vat::balance_kind::tax_invoice_scheme_kind;
use module_sdk_ledger::vat::compensated::{
    LOSS_BY_PURCHASES, LossNature, LossPart, LossParts, LossRow, REDUCED_RATE_RISK, base_of_pool,
    loss_by_receipts, loss_vat_account,
};
use module_sdk_ledger::vat::{VatRate, VatRates, conditional, item_rate_of, liability};

use super::store_parts::{Shelf, StoreParts};
use crate::model::catalogs::Store;
use crate::rules::notices::RetailNotice;

/// The liabilities on a shortage by the purchase cost of the goods bought with VAT. Formerly they were
/// charged on the cost written off, also of the goods bought without VAT.
pub const SHORTAGE_VAT_BY_PURCHASE_COST: ChangedRule = ChangedRule {
    code: "retail.shortage_vat_by_purchase_cost",
    change: "податкові зобов'язання на нестачу рахуються від вартості придбання товару, купленого з ПДВ",
    given_in: &[GivenIn::Form("J0200126")],
};

/// What the goods `taken` from the shelf charge: the missing units bought with VAT and their purchase
/// cost. Units that the store lost before their receipt is entered have no purchase cost: their
/// share of the `cost` written off for all of them.
fn charged(taken: &Taken, cost: Amount) -> LossPart {
    let mut out = LossPart {
        qty: taken.short,
        base: taken.short.share_of(taken.qty(), cost),
    };
    for goods in &taken.pools {
        if let Some(base) = base_of_pool(goods) {
            out.qty += goods.qty;
            out.base += base;
        }
    }
    out
}

/// The missing goods of one document, taken from the store row by row.
pub struct ShortageGoods<'a> {
    ctx: &'a dyn PostingReads,
    doc: &'a Document,
    parts: StoreParts<'a>,
    store: Ref<Warehouse>,
    shelves: BTreeMap<Ref<Item>, Shelf>,
    /// The document keeps the former rule: the base is the cost written off.
    at_cost: bool,
}

impl<'a> ShortageGoods<'a> {
    pub fn new(
        ctx: &'a dyn PostingReads,
        doc: &'a Document,
        store: &Store,
    ) -> Result<ShortageGoods<'a>> {
        let current = acts_on(ctx, &doc.org, &SHORTAGE_VAT_BY_PURCHASE_COST, doc.date)?;
        Ok(ShortageGoods {
            ctx,
            doc,
            parts: StoreParts::new(ctx, doc),
            store: store.warehouse,
            shelves: BTreeMap::new(),
            at_cost: !current,
        })
    }

    /// Whether the document charges the cost written off, by the former rule.
    pub fn charges_cost(&self) -> bool {
        self.at_cost
    }

    /// Takes `qty` of `item`, written off for `cost`, and returns what it charges. A row without an
    /// item (a store that keeps its goods by the sum) is charged on its cost.
    pub fn take(&mut self, item: Option<Ref<Item>>, qty: Qty, cost: Amount) -> Result<LossPart> {
        let Some(item) = item.filter(|_| !self.at_cost) else {
            return Ok(LossPart { qty, base: cost });
        };
        if !self.shelves.contains_key(&item) {
            let mut shelves = self.parts.before(item)?;
            // No shelf: nothing of the item has come to the store yet.
            if let Some(shelf) = shelves.remove(&self.store) {
                self.shelves.insert(item, shelf);
            }
        }
        let taken = self.shelves.entry(item).or_default().write_off(qty);
        Ok(charged(&taken, cost))
    }

    /// The `lost` units of `item` ([`ShortageGoods::take`]) by the rates of the purchases that
    /// brought them. A row without an item is charged at the basic rate, a document of the former
    /// rule at the rate of the card.
    pub fn by_rate(&self, item: Option<Ref<Item>>, lost: LossPart) -> Result<LossParts> {
        let rates = VatRates::on(self.ctx, self.doc.date)?;
        let Some(item) = item else {
            return Ok(LossParts::from([(rates.standard()?, lost)]));
        };
        if self.at_cost {
            return Ok(LossParts::from([(
                item_rate_of(self.ctx, item, &rates)?,
                lost,
            )]));
        }
        loss_by_receipts(self.ctx, self.doc, item, lost, self.parts.receipts(item))
    }
}

/// The base of a conditional supply and its VAT.
#[derive(Clone, Copy, Default)]
struct Accrued {
    base: Amount,
    vat: Amount,
}

/// The conditional supply of one document.
pub struct ConditionalVat<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    rates: VatRates,
    /// The expenses that bear the liabilities.
    expense: acc::Side,
    accrued: BTreeMap<VatRate, Accrued>,
}

impl<'a, 'c> ConditionalVat<'a, 'c> {
    pub fn new(
        ctx: &'a PostingCtx<'c>,
        doc: &'a Document,
        expense: Ref<ExpenseItem>,
    ) -> Result<Self> {
        Ok(ConditionalVat {
            ctx,
            doc,
            rates: VatRates::on(ctx, doc.date)?,
            expense: loss_vat_account(ctx, (&doc.org, doc.date), LossNature::Shortage)?
                .with(Some(expense)),
            accrued: BTreeMap::new(),
        })
    }

    /// Books the VAT on the `lost` goods of a row, by rate ([`ShortageGoods::by_rate`]).
    pub fn accrue(&mut self, lost: &LossParts, content: &str, set: &mut MovementSet) -> Result<()> {
        for (rate, part) in lost {
            self.accrue_at(*rate, part.base, content, set)?;
        }
        Ok(())
    }

    /// Books the VAT on `base` at `rate`. The liabilities of the event go to 641
    /// ([`module_sdk_ledger::vat::liability`]), so the consolidated tax invoice books nothing, like
    /// for a stock write-off. The VAT is calculated to the kopeck (п. 4 абз. 2 Порядку № 1307).
    fn accrue_at(
        &mut self,
        rate: VatRate,
        base: Amount,
        content: &str,
        set: &mut MovementSet,
    ) -> Result<()> {
        let Some(percent) = self.rates.percent(rate).filter(|p| !p.is_zero()) else {
            return Ok(());
        };

        let vat = base.percent(percent, Rounding::Kopeck);
        if vat.is_zero() {
            return Ok(());
        }
        let kind = tax_invoice_scheme_kind(self.ctx)?;
        set.entry(liability::direct(
            acc::entry(
                self.expense.clone(),
                acc::TAX_LIABILITIES.with((None, None, kind)),
                vat,
            )
            .content(format!("{content}, {}", self.doc.number)),
            liability::vat_tax_id(self.ctx)?.as_deref(),
        ));
        let accrued = self.accrued.entry(rate).or_default();
        accrued.base += base;
        accrued.vat += vat;
        Ok(())
    }

    /// The events of `vat_events` for the consolidated tax invoice of type 13, by the rates.
    pub fn events(self, set: &mut MovementSet) {
        for (rate, Accrued { base, vat }) in self.accrued {
            if vat.is_zero() {
                continue;
            }
            set.movement(conditional::event(
                &self.rates,
                rate,
                base,
                vat,
                &self.doc.doc_type,
            ));
        }
    }
}

/// The warnings of a posted document about the `lost` goods bought at a reduced rate: the tax
/// service names the basic one for written-off stock. A document of the former rule gives none.
pub fn reduced_rate_warnings(
    ctx: &dyn PostingReads,
    doc: &Document,
    lost: &[LossRow],
    at: &str,
) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    if !acts_on(ctx, &doc.org, &LOSS_BY_PURCHASES, doc.date)? {
        return Ok(out);
    }
    for row in lost.iter().filter(|row| row.has_reduced_rate()) {
        let name = ctx.repr(&row.item.to_string())?;
        out.push(
            Notice::new(
                RetailNotice::LossReducedRate,
                format!("«{name}» куплено за зниженою ставкою ПДВ — {REDUCED_RATE_RISK}"),
            )
            .at(at),
        );
    }
    Ok(out)
}
