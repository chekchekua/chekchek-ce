//! The base and the rate of the liabilities on goods lost or used outside the business activity
//! (пп. «г» п. 198.5 ПКУ): a shortage and spoilage in a warehouse and in a store, a defect above the
//! norms, a shortage of work in progress.
//!
//! **Basis.** п. 198.5 ПКУ, абз. 1, charges the liabilities on goods «придбаними … з податком на
//! додану вартість», and п. 189.1 takes the base «виходячи з вартості їх придбання». So what was
//! bought without VAT gives nothing, and the rest is charged at the rate it was bought at: the
//! liabilities compensate the credit claimed. The tax service names the basic rate in its answer on
//! written-off stock (ЗІР 101.04 № 31344), so a base bought at a reduced rate comes with a warning
//! ([`REDUCED_RATE_RISK`]).
//!
//! **One place for the rate.** Every document of a loss asks [`loss_rate`] what to charge on a
//! purchase: another reading of the law changes that function only.
//!
//! **Which goods are lost.** Under FIFO, the batches that the costing wrote off, each by its
//! purchase. Under the weighted average cost the batches lose their individuality (НП(С)БО 9 п. 18,
//! 19), so a loss takes the goods bought with VAT and without it in the proportion they lie in the
//! stock ([`StockParts`](crate::accounting::stock::vat_parts::StockParts)), and the rates in the
//! proportion of the purchases of the item. The units written off beyond the stock have no purchase:
//! the rate of the card decides. In an own product, the purchases it is made of
//! ([`ProductMaterials`]).

use std::collections::BTreeMap;

use kernel::{Amount, Date, Exact, Id, Qty, Rounding};

use super::average::AverageParts;
use super::purchased::{divided, weights_of_document, weights_of_purchases};
use super::{ByRate, CoverCredit, cover_credit, is_fifo, is_product};
use crate::accounting::caps::Cap;
use crate::accounting::chart::{ChartAccount, acc};
use crate::accounting::kinds::ExpenseItem;
use crate::accounting::ports::ProductMaterials;
use crate::accounting::settlements::Side;
use crate::accounting::stock::register::StockRecord;
use crate::accounting::stock::vat_parts::{IssueKind, Pool, PoolGoods};
use crate::accounting::vat::conditional::{
    BatchCosts, ConditionalMark, Mark, WrittenOff, attrs, by_purchases, mark_of,
    with_purchase_base, with_purchases,
};
use crate::accounting::vat::goods_vat::goods_vat;
use crate::accounting::vat::rates::VatRate;
use crate::accounting::vat::{VatRates, item_rate_of};
use crate::error::Result;
use crate::kinds::Item;
use crate::platform::document::{CostingRequest, Document};
use crate::platform::meta::fields::Row;
use crate::posting::PostingReads;
use crate::posting::memo::CallMemo;
use crate::rule_start::{ChangedRule, GivenIn, acts_on};
use crate::typed::{AnyDocRef, DocFields, FieldSet, Ref};

/// The liabilities on a loss written off a warehouse or a store take what was bought with VAT, at
/// the rate of its purchase. Formerly they were charged at the rate of the card of the item, in a
/// warehouse also on the goods bought without VAT.
pub const LOSS_BY_PURCHASES: ChangedRule = ChangedRule {
    code: "engine.loss_by_purchases",
    change: "податкові зобов'язання на втрати рахуються лише від товару, купленого з ПДВ, і за ставкою його придбання",
    given_in: &[GivenIn::VatReturn],
};

/// The liabilities on a shortage and spoilage are on 947 in every place. Formerly those of a store
/// and of the work in progress were on 949, and only those of a warehouse on 947.
pub const LOSS_VAT_ACCOUNT: ChangedRule = ChangedRule {
    code: "engine.loss_vat_account",
    change: "податкові зобов'язання на нестачу й псування в магазині та незавершеному виробництві йдуть на рахунок 947, а не 949",
    given_in: &[GivenIn::VatReturn],
};

/// What the accountant risks when the base has goods bought at a reduced rate.
pub const REDUCED_RATE_RISK: &str = "ПЗ нараховано за ставкою придбання. ДПС у роз'ясненні про списання запасів (ЗІР 101.04 № 31344) пише про основну ставку: оцініть ризик";

/// The rate of the liabilities on a loss of goods bought at the rate `purchase`: the same one. The
/// only place that decides it, for every document of a loss.
pub fn loss_rate(purchase: VatRate) -> VatRate {
    purchase
}

/// What a loss is: it decides the sub-account of 94 for the liabilities on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LossNature {
    /// A shortage and spoilage (Інструкція № 291, 947), whoever compensates it.
    Shortage,
    /// A defect. Інструкція № 291 keeps it on 24, apart from the shortages.
    Defect,
}

/// The expense account of the liabilities on a loss of `org` on `date`. They are a part of the loss:
/// of a shortage 947, wherever its cost goes (on 91 the tax would settle in the stock of products),
/// of a defect 949 «витрати, які не знайшли відображення на інших субрахунках рахунку 94». A
/// write-off of a warehouse names the account in its row, 947 for a shortage too.
pub fn loss_vat_account(
    ctx: &dyn PostingReads,
    (org, date): (&Id, Date),
    nature: LossNature,
) -> Result<ChartAccount<(Option<ExpenseItem>,)>> {
    if nature == LossNature::Shortage && acts_on(ctx, org, &LOSS_VAT_ACCOUNT, date)? {
        return Ok(acc::SHORTAGES_AND_SPOILAGE);
    }
    Ok(acc::OTHER_OPERATING_EXPENSE_ITEMS)
}

/// The purchases `bought` in a loss, by the rate of the liabilities on them ([`loss_rate`]).
pub fn loss_by_rate(bought: ByRate) -> ByRate {
    let mut out = ByRate::new();
    for (rate, cost) in bought {
        *out.entry(loss_rate(rate)).or_insert(Amount::ZERO) += cost;
    }
    out
}

/// Whether `rate` is a reduced one, which the tax service does not name for a loss.
pub fn is_reduced(rate: VatRate) -> bool {
    matches!(rate, VatRate::Seven | VatRate::Fourteen)
}

/// The lost goods charged at one rate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LossPart {
    /// The units bought with VAT.
    pub qty: Qty,
    /// The base of the liabilities on them.
    pub base: Amount,
}

/// What a lost row charges, by the rate of the liabilities.
pub type LossParts = BTreeMap<VatRate, LossPart>;

/// A lost row of a posted document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LossRow {
    pub item: Ref<Item>,
    pub parts: LossParts,
}

impl LossRow {
    /// `qty` lost units of the product `item`, whose purchases are `bought` by rate: the units lie
    /// on the rates in their proportion.
    pub fn of_product(item: Ref<Item>, qty: Qty, bought: &ByRate) -> Result<LossRow> {
        let bought: Vec<_> = bought.iter().map(|(rate, a)| (*rate, *a)).collect();
        Ok(LossRow {
            item,
            parts: product_parts(qty, &bought)?,
        })
    }

    /// Whether a part of the base was bought at a reduced rate ([`REDUCED_RATE_RISK`]).
    pub fn has_reduced_rate(&self) -> bool {
        self.parts
            .iter()
            .any(|(rate, part)| is_reduced(*rate) && part.base.is_positive())
    }

    /// The rows of the consolidated tax invoice of the loss
    /// ([`SupplyRows`](crate::accounting::vat::conditional::SupplyRows)): one per rate.
    pub fn supply_rows(&self) -> Vec<Row> {
        self.parts
            .iter()
            .map(|(rate, part)| {
                let mut row = Row::new();
                SupplyRow {
                    item: Some(self.item),
                    qty: part.qty,
                    amount: part.base,
                    vat_rate: Some(*rate),
                }
                .write(&mut row);
                row
            })
            .collect()
    }
}

/// A row of a consolidated tax invoice of type 13 for lost goods.
#[derive(DocFields, Debug, Clone, PartialEq)]
struct SupplyRow {
    #[field(no_meta)]
    item: Option<Ref<Item>>,
    #[field(no_meta, default)]
    qty: Qty,
    #[field(no_meta, default)]
    amount: Amount,
    #[field(no_meta)]
    vat_rate: Option<VatRate>,
}

/// The mark of the costing request that writes off `qty` of `item` lost by `doc`. `entered` is the
/// purchase price of the row that the accountant stated (stock written down below it).
pub fn loss_mark(
    ctx: &dyn PostingReads,
    doc: &Document,
    item: Ref<Item>,
    qty: Qty,
    entered: Option<Amount>,
) -> Result<Mark> {
    let rates = VatRates::on(ctx, doc.date)?;
    let card = item_rate_of(ctx, item, &rates)?;
    let mark = attrs(card, entered);
    if !acts_on(ctx, &doc.org, &LOSS_BY_PURCHASES, doc.date)? {
        return Ok(mark);
    }

    let port = match ctx.port::<dyn ProductMaterials>() {
        Some(port) if is_product(ctx, &item.id())? => port,
        Some(_) | None => return Ok(by_purchases(mark)),
    };
    // One pass: the composition of a semi-finished product once, however often it was issued.
    let _memo = CallMemo::enter(ctx);
    if let Some(bought) = port.purchased_cost(ctx, &doc.org, item, qty, doc.date, &[])? {
        let bought = at_least(loss_by_rate(bought), entered, loss_rate(card));
        return Ok(with_purchases(mark, &bought));
    }
    let materials = port.materials_cost(ctx, &doc.org, item, qty, doc.date)?;
    Ok(with_purchase_base(mark, Some(materials)))
}

/// `bought`, not less than the base the accountant `entered`, which then lies on the rates in the
/// proportion of the purchases (at the rate of the `card` when nothing was bought).
fn at_least(bought: ByRate, entered: Option<Amount>, card: VatRate) -> ByRate {
    let total = bought.values().fold(Amount::ZERO, |acc, a| acc + *a);
    let Some(entered) = entered.filter(|e| *e > total) else {
        return bought;
    };
    if !total.is_positive() {
        return ByRate::from([(card, entered)]);
    }
    let weights = bought
        .iter()
        .map(|(rate, a)| (*rate, Exact::from(*a)))
        .collect();
    divided(entered, &weights)
}

/// The base of the liabilities on the lost `goods` of a pool of the stock: their purchase price, of
/// goods with the use of ст. 199 ПКУ the share of the taxable supplies (the rest was compensated at
/// the purchase). `None` when there is no credit to compensate: the goods bought without VAT, and
/// those whose liabilities were charged at the purchase (абз. 8 п. 198.5 ПКУ). The liabilities of a
/// use outside the business activity do not wait for the tax invoice of the supplier.
pub fn base_of_pool(goods: &PoolGoods) -> Option<Amount> {
    match goods.pool {
        Pool::NoVat | Pool::Untaxed => None,
        Pool::Credited | Pool::Pending(_) => Some(goods.cost),
        Pool::Mixed(_, share) => {
            Some((Exact::from(goods.cost) * Exact::new(share.fraction())).round(Rounding::Kopeck))
        }
    }
}

/// The lost units bought with VAT and their purchase cost, by the rates of the purchases.
#[derive(Debug, Clone, Default)]
struct Lost {
    /// The cost of all the lost units, also of those bought without VAT.
    cost: Exact,
    parts: BTreeMap<VatRate, (Exact, Exact)>,
}

impl Lost {
    /// Adds `qty` units charged on `base`, bought at the rates of `weights`.
    fn charge(&mut self, qty: Exact, base: Exact, weights: &BTreeMap<VatRate, Exact>) {
        let sum = weights.values().fold(Exact::ZERO, |acc, w| acc + *w);
        for (rate, weight) in weights {
            let Some(share) = weight.checked_div(sum) else {
                continue;
            };
            let (units, cost) = self
                .parts
                .entry(loss_rate(*rate))
                .or_insert((Exact::ZERO, Exact::ZERO));
            *units += qty * share;
            *cost += base * share;
        }
    }

    /// The units bought with VAT.
    fn qty(&self) -> Exact {
        self.parts.values().fold(Exact::ZERO, |acc, p| acc + p.0)
    }

    /// The parts of a row of `qty` units written off for `written`: the share of what was bought
    /// with VAT in the lost cost, not less than the share of the units in the price `entered`.
    fn parts(&self, qty: Qty, written: Amount, entered: Option<Amount>) -> LossParts {
        let charged = self.parts.values().fold(Exact::ZERO, |acc, p| acc + p.1);
        // 450,00 × 250 / (250 + 200) = 250,00
        let base = match charged.checked_div(self.cost) {
            Some(share) => (Exact::from(written) * share).round(Rounding::Kopeck),
            None => written,
        };
        let stated = entered.map(|e| self.qty().to_qty().share_of(qty, e));
        let base = match stated {
            Some(stated) => stated.max_of(base),
            None => base,
        };

        // Goods written down to nothing have no cost to weigh the rates by: their units do.
        let by_cost = charged.checked_div(charged).is_some();
        let weights = self
            .parts
            .iter()
            .map(|(rate, (units, cost))| (*rate, if by_cost { *cost } else { *units }))
            .collect();
        divided(base, &weights)
            .into_iter()
            .filter_map(|(rate, base)| {
                let (units, _) = self.parts.get(&rate)?;
                let qty = units.to_qty();
                Some((rate, LossPart { qty, base }))
            })
            .collect()
    }
}

/// The lost rows of one document.
pub(in crate::accounting::vat) struct Losses<'a> {
    ctx: &'a dyn PostingReads,
    doc: &'a Document,
    /// The stock of an item under the average cost before the document, less what its earlier rows
    /// took.
    average: BTreeMap<Id, AverageParts>,
}

impl<'a> Losses<'a> {
    pub(in crate::accounting::vat) fn of(ctx: &'a dyn PostingReads, doc: &'a Document) -> Self {
        Losses {
            ctx,
            doc,
            average: BTreeMap::new(),
        }
    }

    /// What the row of `request` with the `mark` of [`loss_mark`] charges, when the costing wrote
    /// off `written` for it, by `batches` under FIFO.
    pub(in crate::accounting::vat) fn parts(
        &mut self,
        request: &CostingRequest,
        mark: &ConditionalMark,
        (written, batches): (Amount, Option<&BatchCosts>),
    ) -> Result<LossParts> {
        let item: Ref<Item> = Ref::new(request.item);
        let card = mark.line.rate;
        let lost = if is_fifo(self.ctx, &self.doc.org, item, self.doc.date)? {
            self.of_batches(request, card, (written, batches))?
        } else {
            self.of_average(request, card)?
        };
        Ok(lost.parts(request.qty, written, mark.line.min_base))
    }

    /// The units of the batches written off, each by its purchase.
    fn of_batches(
        &self,
        request: &CostingRequest,
        card: VatRate,
        (written, batches): (Amount, Option<&BatchCosts>),
    ) -> Result<Lost> {
        let item: Ref<Item> = Ref::new(request.item);
        let (org, on) = (&self.doc.org, self.doc.date);
        let mut lost = Lost::default();
        let (mut units, mut priced) = (Qty::ZERO, Amount::ZERO);
        for (batch, (qty, cost)) in batches.into_iter().flatten() {
            units += *qty;
            priced += *cost;
            lost.cost += Exact::from(*cost);

            let cover = cover_credit(self.ctx, org, AnyDocRef(*batch), item, on)?;
            let share = match cover.credit {
                CoverCredit::NoCredit => continue,
                CoverCredit::Credited | CoverCredit::Pending(_) => Exact::new(1.into()),
                CoverCredit::Mixed(share) => Exact::new(share.fraction()),
            };
            let with_vat = Exact::from(cover.goods.split_cost(*cost).0);
            let weights = weights_of_document(self.ctx, batch, item, (card, *cost))?;
            lost.charge(
                Exact::from(cover.goods.split(*qty).0),
                with_vat * share,
                &weights,
            );
        }

        let beyond = (request.qty - units).max_of(Qty::ZERO);
        let cost = (written - priced).max_of(Amount::ZERO);
        lost.beyond(card, beyond, Exact::from(cost));
        Ok(lost)
    }

    /// The units in the proportion of the stock before the document.
    fn of_average(&mut self, request: &CostingRequest, card: VatRate) -> Result<Lost> {
        let item: Ref<Item> = Ref::new(request.item);
        if !self.average.contains_key(&request.item) {
            let before = (self.doc.moment(), &self.doc.id);
            let parts = AverageParts::before(self.ctx, &self.doc.org, item, before)?;
            self.average.insert(request.item, parts);
        }
        let taken = self
            .average
            .entry(request.item)
            .or_default()
            .parts
            .issue(IssueKind::Taxed, request.qty);

        let mut lost = Lost::default();
        let (mut units, mut base) = (Exact::ZERO, Exact::ZERO);
        for goods in &taken.pools {
            lost.cost += Exact::from(goods.cost);
            if let Some(charged) = base_of_pool(goods) {
                units += Exact::from(goods.qty);
                base += Exact::from(charged);
            }
        }
        if !units.is_zero() {
            let weights = weights_of_purchases(self.ctx, self.doc, item, card)?;
            lost.charge(units, base, &weights);
        }

        let priced = Exact::from(request.qty - taken.short);
        let cost = match (lost.cost * Exact::from(taken.short)).checked_div(priced) {
            Some(cost) => cost,
            // Nothing was in the stock.
            None => Exact::new(1.into()),
        };
        lost.beyond(card, taken.short, cost);
        Ok(lost)
    }
}

impl Lost {
    /// Adds `qty` units written off beyond the stock for `cost`.
    fn beyond(&mut self, card: VatRate, qty: Qty, cost: Exact) {
        if !qty.is_positive() {
            return;
        }
        self.cost += cost;
        let rate = BTreeMap::from([(card, Exact::new(1.into()))]);
        self.charge(Exact::from(qty), cost, &rate);
    }
}

/// The lost rows of the posted `doc` with what each charges, for its consolidated tax invoice.
/// `None` when the document keeps the former rule or has no row with a mark.
pub fn loss_rows(ctx: &dyn PostingReads, doc: &Document) -> Result<Option<Vec<LossRow>>> {
    let mut requests: Vec<CostingRequest> = ctx
        .recorder_costing_requests(&doc.id)?
        .into_iter()
        .map(|r| r.request)
        .filter(|r| r.register == StockRecord::CODE)
        .collect();
    requests.sort_by_key(|r| r.line_no);

    let written_off = WrittenOff::read(ctx, doc, &[StockRecord::CODE])?;
    let mut losses = Losses::of(ctx, doc);
    let mut out = Vec::new();
    for request in &requests {
        let Some(mark) = mark_of(request)? else {
            continue;
        };
        let parts = if let Some(purchases) = &mark.purchases {
            product_parts(request.qty, purchases)?
        } else if mark.by_purchases {
            losses.parts(request, &mark, written_off.of_row(request))?
        } else {
            return Ok(None);
        };
        out.push(LossRow {
            item: Ref::new(request.item),
            parts,
        });
    }
    Ok((!out.is_empty()).then_some(out))
}

/// The purchases in `qty` units of a product, with the units in their proportion.
fn product_parts(qty: Qty, purchases: &[(VatRate, Amount)]) -> Result<LossParts> {
    if purchases.is_empty() {
        return Ok(LossParts::new());
    }
    let weights: Vec<_> = purchases.iter().map(|(_, a)| a.decimal()).collect();
    let units = Qty::allocate(qty, &weights)?;
    Ok(purchases
        .iter()
        .zip(units)
        .map(|((rate, base), qty)| (*rate, LossPart { qty, base: *base }))
        .collect())
}

/// `lost` goods of `item` that a store does not keep by batches, by the rates of the `receipts`
/// that brought the item to the stores: the document and the cost it brought with the credit. A
/// transfer from a warehouse brings the goods at the rates of the purchases of the warehouse.
pub fn loss_by_receipts(
    ctx: &dyn PostingReads,
    doc: &Document,
    item: Ref<Item>,
    lost: LossPart,
    receipts: &[(AnyDocRef, Amount)],
) -> Result<LossParts> {
    let rates = VatRates::on(ctx, doc.date)?;
    let card = item_rate_of(ctx, item, &rates)?;
    if !acts_on(ctx, &doc.org, &LOSS_BY_PURCHASES, doc.date)? {
        return Ok(LossParts::from([(card, lost)]));
    }

    let mut weights: BTreeMap<VatRate, Exact> = BTreeMap::new();
    for (receipt, cost) in receipts {
        for (rate, weight) in receipt_weights(ctx, doc, item, (receipt.id(), *cost), card)? {
            *weights.entry(rate).or_insert(Exact::ZERO) += weight;
        }
    }
    if weights.values().all(|w| w.is_zero()) {
        weights = BTreeMap::from([(card, Exact::new(1.into()))]);
    }
    let mut goods = Lost {
        cost: Exact::from(lost.base),
        ..Lost::default()
    };
    goods.charge(Exact::from(lost.qty), Exact::from(lost.base), &weights);
    Ok(goods.parts(lost.qty, lost.base, None))
}

/// The weights of the rates of the goods of `item` that a receipt brought to a store for `cost`.
fn receipt_weights(
    ctx: &dyn PostingReads,
    doc: &Document,
    item: Ref<Item>,
    (receipt, cost): (Id, Amount),
    card: VatRate,
) -> Result<BTreeMap<VatRate, Exact>> {
    let is_purchase = ctx
        .document_type_of(&receipt)?
        .is_some_and(|t| ctx.app().document_has(&t, Cap::Supply(Side::Supplier)));
    if is_purchase {
        if goods_vat(ctx, &receipt, item)?.is_without_vat() {
            return Ok(BTreeMap::new());
        }
        return weights_of_document(ctx, &receipt, item, (card, cost));
    }

    let from_warehouse = ctx.recorder_movements(&receipt)?.iter().any(|m| {
        m.register == StockRecord::CODE
            && m.sign < 0
            && m.row.dim(StockRecord::F.item.name()) == Some(item.to_string().as_str())
    });
    let bought = if from_warehouse {
        weights_of_purchases(ctx, doc, item, card)?
    } else {
        BTreeMap::new()
    };
    let sum = bought.values().fold(Exact::ZERO, |acc, w| acc + *w);
    if sum.is_zero() {
        return Ok(BTreeMap::from([(card, Exact::from(cost))]));
    }
    Ok(bought
        .into_iter()
        .filter_map(|(rate, w)| Some((rate, (Exact::from(cost) * w).checked_div(sum)?)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exact(n: i64) -> Exact {
        Exact::from(Amount::from_int(n))
    }

    #[test]
    fn a_loss_charges_the_share_bought_with_vat() {
        // 25 units bought at 14 % for 250,00 and 25 without VAT for 200,00, written off for 450,00.
        let mut lost = Lost {
            cost: exact(450),
            ..Lost::default()
        };
        let rates = BTreeMap::from([(VatRate::Fourteen, exact(1))]);
        lost.charge(exact(25), exact(250), &rates);
        let parts = lost.parts(Qty::from_int(50), Amount::from_int(450), None);
        let part = LossPart {
            qty: Qty::from_int(25),
            base: Amount::from_int(250),
        };
        assert_eq!(parts, LossParts::from([(VatRate::Fourteen, part)]));
    }

    #[test]
    fn a_stated_price_is_the_least_base() {
        // The price 120,00 of the whole row; half of it was bought with VAT.
        let mut lost = Lost {
            cost: exact(40),
            ..Lost::default()
        };
        lost.charge(
            exact(5),
            exact(20),
            &BTreeMap::from([(VatRate::Seven, exact(1))]),
        );
        let entered = Some(Amount::from_int(120));
        let parts = lost.parts(Qty::from_int(10), Amount::from_int(40), entered);
        assert_eq!(
            parts.get(&VatRate::Seven).map(|p| p.base),
            Some(Amount::from_int(60))
        );
    }

    #[test]
    fn a_stated_base_of_a_product_lies_on_the_rates_of_its_purchases() {
        let bought = ByRate::from([
            (VatRate::Fourteen, Amount::from_int(30)),
            (VatRate::Twenty, Amount::from_int(10)),
        ]);
        let out = at_least(bought, Some(Amount::from_int(80)), VatRate::Twenty);
        assert_eq!(out.get(&VatRate::Fourteen), Some(&Amount::from_int(60)));
        assert_eq!(out.get(&VatRate::Twenty), Some(&Amount::from_int(20)));
    }
}
