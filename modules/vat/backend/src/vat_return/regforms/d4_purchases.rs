//! Columns 6–9 of table 2 of Д4 (J0299326): the volumes of the purchases used in the exempt
//! supplies of a period. [`super::d4`] takes them for the VAT not paid because of the benefit
//! (column 4, розд. V-1 п. 3 Порядку № 21).

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::Cap;
use module_sdk_ledger::core_catalogs::{Item, ItemData, ItemKind};
use module_sdk_ledger::kernel::dates::OPEN_START;
use module_sdk_ledger::ports::{ExemptGoods, ProductMaterials};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::stock::vat_parts::Pool;
use module_sdk_ledger::tax_profile::VatReturnPeriod;
use module_sdk_ledger::typed::{AnyDocRef, Ref, TypedRow};
use module_sdk_ledger::vat::compensated::Compensated;
use module_sdk_ledger::vat::conditional::{ConditionalTarget, Use, mark_of};
use module_sdk_ledger::vat::goods_vat::{GoodsVat, goods_vat};

use super::period::over;
use crate::domain::rows::sums_by_rate;
use crate::invoices::documents::generator::partial;
use crate::invoices::documents::rows::{InvoiceRow, ROWS};
use crate::invoices::documents::tax_adjustment::TaxAdjustmentHeader;
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::documents::{INCOMING, TAX_ADJUSTMENT};
use crate::invoices::queries::compensating::compensated_goods;
use crate::invoices::queries::first_event::{SpecialKind, load_special};
use crate::model::codes::AdjustmentReason;
use crate::vat_return::domain::lines::L5_1;
use crate::vat_return::queries::declaration::{self, exempt_volumes, months_of};

/// The volumes (without VAT) of the purchases used in the exempt supplies of a period, that is,
/// columns 6–9 of table 2 of Д4 (the form's footnotes): at 20 / 7 / 14 % with liabilities under
/// п. 198.5, 199.1 ПКУ (columns 6, 7, 9), and exempt and at the zero rate (column 8).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct ExemptPurchases {
    pub(super) rate20: Amount,
    pub(super) rate7: Amount,
    pub(super) rate14: Amount,
    pub(super) exempt_or_zero: Amount,
}

impl ExemptPurchases {
    pub(super) fn sum(&self) -> Amount {
        self.rate20 + self.rate7 + self.rate14 + self.exempt_or_zero
    }

    /// Returns the share `base` / `total` of every volume, to the kopeck. When several benefits
    /// share the purchases, each gets its part in proportion to column 5 (unverified).
    pub(super) fn share(&self, base: Amount, total: Amount) -> ExemptPurchases {
        let part = |a: Amount| {
            if total.is_zero() {
                Amount::ZERO
            } else {
                module_sdk_ledger::kernel::Exact::new(
                    a.decimal() * base.decimal() / total.decimal(),
                )
                .round(module_sdk_ledger::kernel::Rounding::Kopeck)
            }
        };
        ExemptPurchases {
            rate20: part(self.rate20),
            rate7: part(self.rate7),
            rate14: part(self.rate14),
            exempt_or_zero: part(self.exempt_or_zero),
        }
    }

    pub(super) fn minus(&self, o: ExemptPurchases) -> ExemptPurchases {
        ExemptPurchases {
            rate20: self.rate20 - o.rate20,
            rate7: self.rate7 - o.rate7,
            rate14: self.rate14 - o.rate14,
            exempt_or_zero: self.exempt_or_zero - o.exempt_or_zero,
        }
    }

    pub(super) fn plus(&mut self, o: ExemptPurchases) {
        self.rate20 += o.rate20;
        self.rate7 += o.rate7;
        self.rate14 += o.rate14;
        self.exempt_or_zero += o.exempt_or_zero;
    }

    fn add(&mut self, rate: &str, base: Amount) {
        match rate {
            "20" => self.rate20 += base,
            "7" => self.rate7 += base,
            "14" => self.rate14 += base,
            _ => self.exempt_or_zero += base,
        }
    }
}

/// The purchases used in the exempt supplies of `period` (columns 6–9 of table 2 of Д4). Footnote
/// *** of the Д4 form (наказ № 21 у ред. наказу № 400; ЗІР 101.24 № 42244) says «У графах 6 - 9
/// відображаються обсяги операцій з придбання товарів/послуг, які придбані у поточному та
/// попередніх звітних (податкових) періодах, які у поточному звітному (податковому) періоді
/// використані в пільгових операціях», so what counts is the period of the use, not of the
/// purchase:
///
/// * the liabilities that an exempt use charges when it happens (the `EXEMPT_USE` events of the
///   consolidated tax invoice of type 09, and in databases of an earlier release also `CONDITIONAL`
///   events with reason type 09): goods bought with the credit and sold exempt or given to a
///   charity, and non-current assets, пп. «б» п. 198.5 ПКУ. Their base counts, by rate. The event
///   of a purchase marked «Лише у звільнених від оподаткування операціях» is not the use: its
///   liabilities are charged on the date of the purchase (абз. 8 п. 198.5), and the purchase is
///   taken below. Nor is the event of an issue of materials into the production of an exempt
///   product (materials bought with the credit, абз. 9 п. 198.5): those are used with the products,
///   like the marked ones below;
/// * the purchases marked «Лише у звільнених від оподаткування операціях» on an incoming tax
///   invoice. Goods ([`ItemKind::Goods`]) count when written off to an exempt supply
///   ([`used_goods`]). Raw materials and semis, and materials bought with the credit and
///   issued into an exempt product, count in the month the products made of them are supplied
///   exempt ([`used_marked_materials`]: «а не в момент передачі сировини у виробництво»). Services
///   count in the month of the purchase, which is the month they are consumed in. Low-value items
///   also count in the month of the purchase (taken as the month they are put into use,
///   unverified). All rates count; exempt and zero-rate purchases go into column 8;
/// * goods bought from a VAT payer exempt or at the zero rate without the mark (such a purchase
///   bears no credit, so no mark is needed) and written off to an exempt supply go into column 8
///   ([`used_goods`]): Порядок № 21 розд. V-1 п. 3 names «обсяги операцій з
///   придбання товарів/послуг, необоротних активів, які звільнені від оподаткування та/або
///   оподатковуються за ставкою 0 відсотків, які використані в операціях, звільнених від
///   оподаткування» without requiring a mark, and leaves out only the purchases «у осіб, які не
///   зареєстровані як платники податку»;
/// * the goods of the same two kinds whose exempt supply leaves no marked request of the register
///   `stock` (a store at sale prices, a transfer on commission): the port [`ExemptGoods`];
/// * the goods of a return come off with the adjustment that takes their volume off line 5.1
///   ([`returned_by_item`]);
/// * the liabilities of a partial use (ст. 199, п. 199.1) — the part of their base in the
///   consolidated tax invoice of type 09 (`crate::invoices::documents::generator::partial`).
pub(super) fn exempt_purchases(
    ctx: &ReadCtx<'_>,
    org: &Id,
    span: &VatReturnPeriod,
) -> Result<ExemptPurchases> {
    let exempt = declaration::span_figures_but_10_4(ctx, org, span)?
        .exact(&L5_1)
        .0;
    let mut used = Used {
        ctx,
        org,
        span,
        out: ExemptPurchases::default(),
        materials: ExemptPurchases::default(),
        materials_before: ExemptPurchases::default(),
    };
    used.add_uses()?;
    let marked = used.add_marked()?;

    // The goods are traced to the exempt supplies of the period. With neither marked goods nor
    // exempt supplies (line 5.1) there is nothing to trace, and the walk over the purchases of the
    // organization is not read.
    let mut out = used.out;
    if !marked.is_empty() || !exempt.is_zero() {
        out.plus(used_goods(ctx, org, span, &marked, !exempt.is_zero())?);
    }
    if !used.materials.sum().is_zero() {
        out.plus(used_marked_materials(
            ctx,
            org,
            span,
            &used.materials,
            &used.materials_before,
        )?);
    }
    Ok(out)
}

/// The purchases used in the exempt supplies of a period, as they are gathered.
struct Used<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    org: &'a Id,
    span: &'a VatReturnPeriod,
    out: ExemptPurchases,
    /// The raw materials (and the semis) bought for the exempt supplies or issued into the
    /// production of an exempt product, through the end of the period.
    materials: ExemptPurchases,
    /// The same materials before the period.
    materials_before: ExemptPurchases,
}

impl Used<'_, '_> {
    /// Adds the bases of the liabilities an exempt or a partial use charges.
    fn add_uses(&mut self) -> Result<()> {
        // A document may have many events; its role is found once.
        let mut recorders: BTreeMap<Id, Recorder> = BTreeMap::new();
        for e in load_special(self.ctx, self.org, OPEN_START, self.span.to())? {
            let base = e.gross - e.vat;
            let within = e.moment.date >= self.span.from();
            match e.kind {
                SpecialKind::ExemptUse => {
                    let recorder = match recorders.get(&e.recorder) {
                        Some(known) => *known,
                        None => {
                            let found = self.recorder_of(&e.recorder)?;
                            recorders.insert(e.recorder, found);
                            found
                        }
                    };
                    match recorder {
                        Recorder::MarkedPurchase => {}
                        // Materials bought with the credit and issued into the production of an
                        // exempt product are used «в тому звітному періоді, коли відбулося пільгове
                        // постачання виготовленої з неї продукції, а не в момент передачі сировини
                        // у виробництво». So they join the materials bought for the exempt
                        // supplies, by the date of the issue; the liabilities of п. 198.5 ПКУ stay
                        // at the issue.
                        Recorder::Production => self.add_material(e.rate, base, within),
                        Recorder::Use if within => self.out.add(e.rate, base),
                        Recorder::Use => {}
                    }
                }
                SpecialKind::PartialUse if within => {
                    let source = AnyDocRef(e.recorder);
                    let period = Period::of(e.moment.date);
                    let kinds = partial::kinds_for(self.ctx, self.org, source, period)?;
                    self.out.add(e.rate, kinds.exempt_sums(base, e.vat).0);
                }
                SpecialKind::PartialUse
                | SpecialKind::MinBase
                | SpecialKind::Conditional
                | SpecialKind::NotObjectUse
                | SpecialKind::AssetLiquidation => {}
            }
        }
        Ok(())
    }

    fn recorder_of(&self, recorder: &Id) -> Result<Recorder> {
        let Some(doc) = self.ctx.document_opt(recorder)? else {
            return Ok(Recorder::Use);
        };
        if doc.doc_type == INCOMING {
            return Ok(Recorder::MarkedPurchase);
        }
        let production = self.ctx.port::<dyn ProductMaterials>();
        Ok(match production {
            Some(p) if p.issues_materials(&doc.doc_type) => Recorder::Production,
            Some(_) | None => Recorder::Use,
        })
    }

    fn add_material(&mut self, rate: &str, base: Amount, within: bool) {
        if !declared_rate(rate) {
            return;
        }
        self.materials.add(rate, base);
        if !within {
            self.materials_before.add(rate, base);
        }
    }

    /// Adds the rows of the marked purchases by what they buy. Returns the volumes of the marked
    /// goods by item: they count when written off.
    fn add_marked(&mut self) -> Result<BTreeMap<Id, ExemptPurchases>> {
        let mut pools: BTreeMap<Id, ExemptPurchases> = BTreeMap::new();
        let mut kinds: BTreeMap<Id, Bought> = BTreeMap::new();
        for doc in marked_purchases(self.ctx, self.org, self.span.to())? {
            let within = doc.date >= self.span.from();
            let mut other: Vec<Row> = Vec::new();
            for row in doc.rows(ROWS) {
                let bought = match row.read(InvoiceRow::F.item)?.map(|r| r.id()) {
                    Some(item) => match kinds.get(&item) {
                        Some(known) => *known,
                        None => {
                            let found = bought_kind(self.ctx, item)?;
                            kinds.insert(item, found);
                            found
                        }
                    },
                    None => Bought::Other,
                };
                match bought {
                    Bought::Goods(item) => {
                        let pool = pools.entry(item).or_default();
                        for (rate, sums) in sums_by_rate(std::slice::from_ref(row))? {
                            pool.add(&rate, sums.base);
                        }
                    }
                    Bought::Materials => {
                        for (rate, sums) in sums_by_rate(std::slice::from_ref(row))? {
                            self.add_material(&rate, sums.base, within);
                        }
                    }
                    Bought::Other if within => other.push(row.clone()),
                    Bought::Other => {}
                }
            }
            for (rate, sums) in sums_by_rate(&other)? {
                if declared_rate(&rate) {
                    self.out.add(&rate, sums.base);
                }
            }
        }
        Ok(pools)
    }
}

fn bought_kind(ctx: &ReadCtx<'_>, item: Id) -> Result<Bought> {
    let Some(card) = ctx.catalog_item_opt(&item)? else {
        return Ok(Bought::Other);
    };
    Ok(match card.data.read(ItemData::F.kind)? {
        // A card without a kind is goods (`ItemKind::of`).
        None | Some(ItemKind::Goods) => Bought::Goods(item),
        Some(ItemKind::Material | ItemKind::Semi) => Bought::Materials,
        Some(ItemKind::LowValue | ItemKind::Product | ItemKind::Service) => Bought::Other,
    })
}

/// The document of an event `EXEMPT_USE` for the columns 6–9 ([`exempt_purchases`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Recorder {
    /// A purchase marked «Лише у звільнених від оподаткування операціях»: its liabilities are
    /// charged at the purchase (абз. 8 п. 198.5 ПКУ), the purchase itself is taken by its rows.
    MarkedPurchase,
    /// An issue of materials into the production of an exempt product (the port
    /// `module_sdk_ledger::ports::ProductMaterials`): used with the products supplied exempt.
    Production,
    /// Any other use in an exempt supply (a sale, a free transfer): used in the period of the
    /// event.
    Use,
}

/// How a row of a marked purchase counts for columns 6–9: as goods of an item (written off to
/// exempt supplies as they are), as raw materials or semis (used in the products supplied exempt),
/// or as anything else (services and low-value items), taken in the month of the purchase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bought {
    Goods(Id),
    Materials,
    Other,
}

/// Whether a purchase rate goes into columns 6–9: a taxed rate into 6, 7 or 9, the exempt and zero
/// rates into 8. The zero rate always names its kind (`0_export`, `0_domestic`).
fn declared_rate(rate: &str) -> bool {
    module_sdk_ledger::vat::is_taxed(rate)
        || matches!(
            module_sdk_ledger::vat::VatRate::parse(rate),
            Some(
                module_sdk_ledger::vat::VatRate::Exempt
                    | module_sdk_ledger::vat::VatRate::ZeroExport
                    | module_sdk_ledger::vat::VatRate::ZeroDomestic
            )
        )
}

/// Returns how much of the raw materials (and semis) was used in the exempt supplies of `period`.
/// These are the materials bought on marked incoming tax invoices, or bought with the credit and
/// issued into the production of an exempt product (`through`: through the end of `period`;
/// `before`: before it). Materials are «використані в пільгових операціях із постачання» in the
/// month the products made of them are supplied exempt, «а не в момент передачі сировини у
/// виробництво». They count at the purchase cost of the materials in those products: the material
/// articles of their planned cost (`module_sdk_ledger::ports::ProductMaterials`), not the whole
/// cost (salary is not a purchase). Materials bought this way are used first: the amount used
/// through a date is
/// `min(the materials in the products supplied exempt, the materials bought)`, and the period takes
/// its growth, split by the rates of the purchases in proportion. A material sold as it is (a row
/// of a sale) counts too if the item has a planned cost. Without the production module nothing
/// counts as used.
fn used_marked_materials(
    ctx: &ReadCtx<'_>,
    org: &Id,
    span: &VatReturnPeriod,
    through: &ExemptPurchases,
    before: &ExemptPurchases,
) -> Result<ExemptPurchases> {
    let Some(port) = ctx.port::<dyn ProductMaterials>() else {
        return Ok(ExemptPurchases::default());
    };
    let (mut in_before, mut in_through) = (Amount::ZERO, Amount::ZERO);
    for r in ctx.costing_requests(org, None, None, None)? {
        if r.moment.date > span.to() {
            break;
        }
        if r.request.register != StockRecord::CODE {
            continue;
        }
        if mark_of(&r.request)?.map(|m| m.target) != Some(ConditionalTarget::Use(Use::Exempt)) {
            continue;
        }
        // 500 шт. × 30,00 (сировина в плановій собівартості) = 15 000,00
        let item = module_sdk_ledger::typed::Ref::new(r.request.item);
        let m = port.materials_cost(ctx, org, item, r.request.qty, r.moment.date)?;
        if r.moment.date < span.from() {
            in_before += m;
        }
        in_through += m;
    }
    let used = |pool: &ExemptPurchases, used: Amount| {
        let bought = pool.sum();
        pool.share(used.min_of(bought).max_of(Amount::ZERO), bought)
    };
    Ok(used(through, in_through).minus(used(before, in_before)))
}

/// The posted incoming tax invoices marked «Лише у звільнених від оподаткування операціях» dated
/// up to `to`.
fn marked_purchases(ctx: &ReadCtx<'_>, org: &Id, to: Date) -> Result<Vec<Document>> {
    let mut marked = Vec::new();
    for d in ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![INCOMING.into()]),
        to: Some(to),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })? {
        if crate::invoices::queries::compensating::usage_of(&d)?
            == Some(crate::model::codes::CreditUsage::Exempt)
            && !crate::invoices::documents::incoming_tax_invoice::awaits(&d)?
        {
            marked.push(d);
        }
    }
    Ok(marked)
}

/// The goods of an item that one document supplied exempt, at their purchase cost.
struct GoodsUse {
    document: Id,
    day: Date,
    qty: Qty,
    cost: UsedCost,
}

/// The purchase cost of goods used in exempt supplies, by what they were bought as. The goods bought
/// with the credit are not here: the liabilities of their use are ([`Used::add_uses`]).
#[derive(Clone, Copy, Default)]
struct UsedCost {
    /// Bought for exempt supplies (a marked purchase): those goods go first.
    marked: Amount,
    /// Bought without VAT: from a seller that is not a VAT payer, exempt, or at the zero rate.
    without_vat: Amount,
    /// The rest of an item exempt by its card, whose uses do not record what they took.
    any: Amount,
}

impl UsedCost {
    fn of<'u>(uses: impl IntoIterator<Item = &'u GoodsUse>) -> UsedCost {
        let mut sum = UsedCost::default();
        for used in uses {
            sum.marked += used.cost.marked;
            sum.without_vat += used.cost.without_vat;
            sum.any += used.cost.any;
        }
        sum
    }

    /// The cost of `qty` of the `all` units.
    fn part(self, qty: Qty, all: Qty) -> UsedCost {
        let part = |cost: Amount| qty.share_of(all, cost);
        UsedCost {
            marked: part(self.marked),
            without_vat: part(self.without_vat),
            any: part(self.any),
        }
    }
}

/// The uses of an item from one place, with what tells the origin of the goods there.
struct Uses {
    list: Vec<GoodsUse>,
    bought: BoughtQty,
}

impl Uses {
    /// The volumes of the purchases in `cost` (`marked`: those of the marked purchases of the item,
    /// split by their rates in proportion; several rates of one item: unverified). Column 8 takes of
    /// the goods bought without VAT the share that came from a VAT payer exempt or at the zero rate:
    /// «Обсяги операцій з придбання … у осіб, які не зареєстровані як платники податку … не
    /// враховуються у такому розрахунку». The stock does not record which purchase a write-off
    /// consumed, so the share is proportional (provisional, the same rule as in the walk of the
    /// uses).
    fn volumes(&self, cost: UsedCost, marked: &ExemptPurchases) -> ExemptPurchases {
        let mut out = marked.share(cost.marked, marked.sum());
        for (used, all) in [
            (cost.without_vat, self.bought.without_vat),
            (cost.any, self.bought.all),
        ] {
            if used.is_positive() && all.is_positive() {
                out.exempt_or_zero += self.bought.payers.min_of(all).share_of(all, used);
            }
        }
        out
    }
}

/// Returns the purchases of the goods used in the exempt supplies of `span`, less the goods
/// returned: the goods bought for exempt supplies (`marked`: their volumes by item) and, if the
/// period has exempt supplies (`supplied`), those bought from a VAT payer exempt or at the zero rate
/// (Порядок № 21 розд. V-1 п. 3). Only goods are traced: raw materials and services bought exempt
/// without the mark are not.
fn used_goods(
    ctx: &ReadCtx<'_>,
    org: &Id,
    span: &VatReturnPeriod,
    marked: &BTreeMap<Id, ExemptPurchases>,
    supplied: bool,
) -> Result<ExemptPurchases> {
    let (from, to) = (span.from(), span.to());
    let returned = returned_by_item(ctx, org, span)?;
    let mut items: BTreeSet<Id> = marked.keys().copied().collect();
    if supplied {
        items.extend(supplied_items(ctx, org, span)?);
        items.extend(returned.keys());
    }

    let goods = Compensated::of(compensated_goods(ctx, org, to, None)?);
    let mut costs = Costs::new();
    let mut out = ExemptPurchases::default();
    for id in items {
        let item = Ref::new(id);
        let pool = match marked.get(&id) {
            Some(pool) => *pool,
            None => ExemptPurchases::default(),
        };
        let returns = match returned.get(&id) {
            Some(returns) => returns.as_slice(),
            None => &[],
        };
        // The goods of a return may have been supplied in any earlier period.
        let since = if returns.is_empty() { from } else { OPEN_START };
        let stock = Uses {
            list: stock_uses(ctx, org, item, (since, to), &goods, &mut costs)?,
            bought: exempt_from_payers_share(ctx, org, &item, to)?,
        };
        let elsewhere = Uses {
            list: uses_past_stock(ctx, org, item, to)?,
            bought: bought_anywhere(ctx, org, item, to)?,
        };

        for uses in [&stock, &elsewhere] {
            let of_period = uses.list.iter().filter(|used| used.day >= from);
            out.plus(uses.volumes(UsedCost::of(of_period), &pool));
        }
        for goods in returns {
            for (uses, cost) in goods.of(&stock, &elsewhere) {
                out = out.minus(uses.volumes(cost, &pool));
            }
        }
    }
    Ok(out)
}

/// The items supplied exempt in `span`.
fn supplied_items(ctx: &ReadCtx<'_>, org: &Id, span: &VatReturnPeriod) -> Result<BTreeSet<Id>> {
    let mut items = BTreeSet::new();
    for r in ctx.costing_requests(org, None, None, None)? {
        if r.moment.date > span.to() {
            break;
        }
        if r.moment.date >= span.from()
            && r.request.register == StockRecord::CODE
            && mark_of(&r.request)?.map(|m| m.target) == Some(ConditionalTarget::Use(Use::Exempt))
        {
            items.insert(r.request.item);
        }
    }
    for provider in ctx.app().contributions::<dyn ExemptGoods>() {
        let supplied = provider.item().items(ctx, org, span.from(), span.to())?;
        items.extend(supplied.iter().map(|item| item.id()));
    }
    Ok(items)
}

/// The exempt uses of `item` from the register `stock` on the days of `within`: a sale at the rate
/// «Звільнено» or a free transfer to a charity (the costing requests marked with the use «б» of
/// п. 198.5 ПКУ), at the cost written off (the purchase price, with the write-down a write-off
/// carries). The parts are those of the walk of the liabilities
/// ([`module_sdk_ledger::vat::compensated`]), stored in the mark: the goods bought with the
/// compensated credit go first; for an item taxed by its card the mark also stores the part bought
/// without VAT, and the rest charges the liabilities at the use.
fn stock_uses(
    ctx: &ReadCtx<'_>,
    org: &Id,
    item: Ref<Item>,
    (from, to): (Date, Date),
    goods: &Compensated,
    costs: &mut Costs,
) -> Result<Vec<GoodsUse>> {
    let mut out = Vec::new();
    for u in goods.uses(ctx, org, item, to, None)? {
        if u.moment.date < from || u.use_ != Use::Exempt || u.register != StockRecord::CODE {
            continue;
        }
        // A request that costing valued at nothing (no stock left to issue) wrote nothing off.
        let Some(written_off) = costs.of(ctx, &u.recorder, u.line_no)? else {
            continue;
        };
        // 21 000,00 × 500 / 700 = 15 000,00
        let part = |qty: Qty| qty.max_of(Qty::ZERO).share_of(u.qty, written_off);
        let marked = u.compensated.min_of(u.qty);
        let mut cost = UsedCost {
            marked: part(marked),
            ..UsedCost::default()
        };
        if u.taxed {
            cost.without_vat = part(u.without_vat.min_of(u.qty));
        } else {
            cost.any = part(u.qty - marked);
        }
        out.push(GoodsUse {
            document: u.recorder,
            day: u.moment.date,
            qty: u.qty,
            cost,
        });
    }
    Ok(out)
}

/// The exempt supplies of `item` through `to` that leave no marked request of `stock`
/// ([`ExemptGoods`]), at the purchase price of the goods.
fn uses_past_stock(
    ctx: &ReadCtx<'_>,
    org: &Id,
    item: Ref<Item>,
    to: Date,
) -> Result<Vec<GoodsUse>> {
    let mut out = Vec::new();
    for provider in ctx.app().contributions::<dyn ExemptGoods>() {
        for used in provider.item().uses(ctx, org, item, to)? {
            out.push(GoodsUse {
                document: used.document,
                day: used.day,
                qty: used.goods.qty(),
                cost: UsedCost {
                    marked: used.goods.cost_of(Pool::Untaxed),
                    without_vat: used.goods.cost_of(Pool::NoVat),
                    any: Amount::ZERO,
                },
            });
        }
    }
    Ok(out)
}

/// Goods of an exempt supply that came back to the organization.
struct ReturnedGoods {
    /// The document of the supply, if the adjusted tax invoice names it.
    supply: Option<Id>,
    qty: Qty,
}

impl ReturnedGoods {
    /// The cost of the goods among the uses they came from: those of their supply, else (an invoice
    /// on an advance or on the sales of a day) all the uses of the item, on average.
    fn of<'u>(&self, stock: &'u Uses, elsewhere: &'u Uses) -> Vec<(&'u Uses, UsedCost)> {
        let places = [stock, elsewhere];
        let of_supply =
            |used: &&GoodsUse| self.supply.is_some_and(|supply| used.document == supply);
        let known = places
            .iter()
            .any(|uses| uses.list.iter().any(|used| of_supply(&used)));
        let chosen = |used: &&GoodsUse| !known || of_supply(used);

        let all: Qty = places
            .iter()
            .flat_map(|uses| uses.list.iter().filter(chosen))
            .fold(Qty::ZERO, |sum, used| sum + used.qty);
        if !all.is_positive() {
            return Vec::new();
        }
        let qty = self.qty.min_of(all);
        places
            .into_iter()
            .map(|uses| {
                let cost = UsedCost::of(uses.list.iter().filter(chosen));
                (uses, cost.part(qty, all))
            })
            .collect()
    }
}

/// The goods returned by the adjustments that line 5.1.1 of the return of `span` counts, by item.
/// Returned goods are no longer used in an exempt supply, so their purchases come off in the period
/// in which the adjustment takes their volume off line 5.1, whatever the day the goods came back
/// (unverified: розд. V-1 Порядку № 21 names no returns).
fn returned_by_item(
    ctx: &ReadCtx<'_>,
    org: &Id,
    span: &VatReturnPeriod,
) -> Result<BTreeMap<Id, Vec<ReturnedGoods>>> {
    let mut out: BTreeMap<Id, Vec<ReturnedGoods>> = BTreeMap::new();
    for (id, _) in over(&months_of(span), |p| exempt_volumes(ctx, org, p))? {
        let Some(doc) = ctx.document_opt(&id)? else {
            continue;
        };
        if doc.doc_type != TAX_ADJUSTMENT {
            continue;
        }
        let f = TaxAdjustmentHeader::F;
        if doc.header.read(f.reason)? != Some(AdjustmentReason::Return) {
            continue;
        }

        let supply = match doc.header.read(f.tax_invoice)? {
            Some(invoice) => supply_of(ctx, invoice.id())?,
            None => None,
        };
        for row in doc.rows(ROWS) {
            let item = row.read(InvoiceRow::F.item)?;
            let qty = row.read(InvoiceRow::F.qty)?;
            if let (Some(item), Some(qty)) = (item, qty) {
                let qty = Qty::new(qty.value());
                out.entry(item.id())
                    .or_default()
                    .push(ReturnedGoods { supply, qty });
            }
        }
    }
    Ok(out)
}

/// The document whose supply the tax invoice `invoice` is drawn up on.
fn supply_of(ctx: &ReadCtx<'_>, invoice: Id) -> Result<Option<Id>> {
    let Some(invoice) = ctx.document_opt(&invoice)? else {
        return Ok(None);
    };
    let source = invoice.header.read(TaxInvoiceHeader::F.source_document)?;
    Ok(source.map(|source| source.id()))
}

/// The goods of `item` bought through `to` into the warehouses and past them ([`ExemptGoods`]).
fn bought_anywhere(ctx: &ReadCtx<'_>, org: &Id, item: Ref<Item>, to: Date) -> Result<BoughtQty> {
    let mut bought = exempt_from_payers_share(ctx, org, &item, to)?;
    for provider in ctx.app().contributions::<dyn ExemptGoods>() {
        for (purchase, qty) in provider.item().bought(ctx, org, item, to)? {
            let goods = goods_vat(ctx, &purchase, item)?;
            bought.payers += goods.exempt_from_payer(qty);
            bought.without_vat += goods.split(qty).1;
            bought.all += qty;
        }
    }
    Ok(bought)
}

/// The cost written off by each row of the use documents (the purchase price, with the write-down a
/// write-off carries), read once per document.
struct Costs(BTreeMap<Id, BTreeMap<i64, Amount>>);

impl Costs {
    fn new() -> Self {
        Costs(BTreeMap::new())
    }

    /// The cost written off by row `line_no` of `recorder`; `None` if nothing was written off.
    fn of(&mut self, ctx: &ReadCtx<'_>, recorder: &Id, line_no: i64) -> Result<Option<Amount>> {
        use module_sdk_ledger::stock::COSTING;
        let by_line = match self.0.entry(*recorder) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => {
                let mut by_line: BTreeMap<i64, Amount> = BTreeMap::new();
                for m in ctx.recorder_movements(recorder)? {
                    if m.register == StockRecord::CODE && m.sign < 0 && m.source == COSTING {
                        *by_line.entry(m.line_no).or_insert(Amount::ZERO) +=
                            m.row.amount(StockRecord::F.amount.name())?
                                + module_sdk_ledger::vat::min_base::carried_writedown(
                                    m.attrs.as_ref(),
                                )?;
                    }
                }
                e.insert(by_line)
            }
        };
        Ok(by_line.get(&line_no).copied())
    }
}

/// The goods of an item bought through a date ([`exempt_from_payers_share`]), quantities.
struct BoughtQty {
    /// From a VAT payer exempt or at the zero rate.
    payers: Qty,
    /// Without VAT at all ([`module_sdk_ledger::vat::compensated::bought_without_vat`]).
    without_vat: Qty,
    /// Every receipt of the item into its own batch (a purchase, an opening balance, a surplus),
    /// without the returns of customers.
    all: Qty,
}

/// Returns three quantities of `item` bought up to and including `through`: the quantity bought
/// from a VAT payer exempt or at the zero rate, the quantity bought without VAT at all and the
/// quantity received at all ([`BoughtQty`]). Both verdicts come from the rows of the item in the
/// purchase ([`module_sdk_ledger::vat::goods_vat`], the source of the liabilities of п. 198.5 ПКУ
/// too): a purchase counts as from a payer if the seller is a VAT payer on its date, the buyer is
/// one too, and the row has an exempt or a zero rate (not «не є об'єктом», not «продавець не є
/// платником ПДВ»).
fn exempt_from_payers_share(
    ctx: &ReadCtx<'_>,
    org: &Id,
    item: &Ref<Item>,
    through: Date,
) -> Result<BoughtQty> {
    let without_vat =
        module_sdk_ledger::vat::compensated::bought_without_vat(ctx, org, *item, through)?
            .into_iter()
            .fold(Qty::ZERO, |acc, (_, q)| acc + q);
    let q = MovementQuery::new(StockRecord::CODE, *org)
        .filter(DimFilter::new().eq(StockRecord::F.item.name(), item))
        .through(MomentBound::end_of_day(through));
    let mut verdicts: BTreeMap<Id, GoodsVat> = BTreeMap::new();
    let (mut payers, mut all) = (Qty::ZERO, Qty::ZERO);
    for m in ctx.movements(&q)? {
        let own_batch = m
            .row
            .dim(StockRecord::F.batch.name())
            .is_some_and(|b| b == m.recorder_id.to_string());
        if m.sign < 0 || !own_batch || is_return(ctx, &m.recorder_id)? {
            continue;
        }
        let goods = match verdicts.get(&m.recorder_id) {
            Some(v) => *v,
            None => {
                let v = goods_vat(ctx, &m.recorder_id, *item)?;
                verdicts.insert(m.recorder_id, v);
                v
            }
        };
        let qty = m.row.qty(StockRecord::F.qty.name())?;
        if qty.is_positive() {
            all += qty;
            payers += goods.exempt_from_payer(qty);
        }
    }
    Ok(BoughtQty {
        payers,
        without_vat,
        all,
    })
}

/// Whether the receipts of `document` are goods that customers brought back: they were bought once,
/// before their sale.
fn is_return(ctx: &ReadCtx<'_>, document: &Id) -> Result<bool> {
    let Some(code) = ctx.document_type_of(document)? else {
        return Ok(false);
    };
    let returns = [Cap::SupplyReturn(Side::Customer), Cap::RetailDailyReport];
    Ok(returns
        .into_iter()
        .any(|cap| ctx.app().document_has(&code, cap)))
}
