//! «Валовий прибуток за номенклатурою» (`trade.sales_gross_profit`): revenue without VAT minus
//! returns and the cost of sales, by item (with its unit), with drill-down to the documents.
//!
//! The figures come from the ledger entries (both primary and calculator ones) of the period:
//! revenue is the net credit of 70x except 704/705, returns and discounts are the net debit of 704,
//! and cost is the net debit of 90x. Sales of materials and low-value items (other current assets,
//! Інструкція 291: revenue 712, cost 943) are included too. The entries of the sales, the customer
//! returns and the sales adjustments carry income and expense items there, so the revenue of a
//! document is spread over its rows of materials and low-value items by their amounts without VAT,
//! and the cost goes to the row of its costing request. A service whose card names another income
//! account (713, 719: Інструкція 291, other operating income) is a sale too: its revenue is spread
//! over the rows of the services that have none on 70.
//!
//! The cost of sales is written by other documents too: the share of a delivery that arrived after
//! the sale («Додаткові витрати на придбання»), a change of the purchase price, a Z-report, a
//! commission agent's report, the closing of the month (the services, the variances of the output).
//! Their entries on 70, 90, 712 and 943 are read as well ([`Scope::others`]), so the cost of the
//! report is that of the accounts (Закон № 996-XIV ст. 9 ч. 3).

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{ItemData, ItemKind};
use module_sdk_ledger::format;
use module_sdk_ledger::kinds::{Counterparty, Item};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::PeriodParams;
use module_sdk_ledger::report::params::read;
use module_sdk_ledger::report::period_subtitle;
use module_sdk_ledger::stock::COSTING;
use module_sdk_ledger::stored_id;
use module_sdk_ledger::typed::{
    FieldSet, Kind, Ref, ReportParams, ReportRow, ReportRowValues, ReportTotals, TypedRow,
};

use crate::documents::codes::{CUSTOMER_RETURN, SALES_ADJUSTMENT, SALES_INVOICE};
use crate::documents::common::{GOODS, SERVICES};
use crate::documents::model::GoodsRow;
use crate::documents::sales_adjustment::AdjustmentGoodsRow;
use crate::rules::TradeNotice;

/// Report code.
const CODE: &str = "trade.sales_gross_profit";
/// The report title.
const TITLE: &str = "Валовий прибуток за номенклатурою";
/// The row of the entries that name no item: a shop that keeps its goods by the sum, a cost of
/// services written off in one entry.
const NO_ITEM: &str = "Не розподілено за номенклатурою";
/// The documents whose rows give the quantities and the materials sold.
const SALES: [&str; 3] = [SALES_INVOICE, CUSTOMER_RETURN, SALES_ADJUSTMENT];

pub struct GrossProfitReport;

/// The report parameters: the period and the counterparty (blank for all of them).
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct GrossProfitParams {
    #[field(flatten)]
    pub period: PeriodParams,
    #[field(label = "Контрагент")]
    pub counterparty: Option<Ref<Counterparty>>,
}

/// A row of the report: an item (the group: its name, its unit and its totals) or a document
/// of it.
#[derive(ReportRow, Debug, Default, Clone)]
struct GrossProfitRow {
    #[column(label = "Номенклатура / документ")]
    name: String,
    /// An item's quantity is in its unit (кг, шт, послуга), because a number alone does not say
    /// what was sold; only the item row has the unit cell.
    #[column(label = "Од.")]
    unit: Option<String>,
    #[column(label = "Кількість")]
    qty: Option<Qty>,
    #[column(label = "Виручка без ПДВ")]
    revenue: Option<Amount>,
    #[column(label = "Повернення без ПДВ")]
    returns: Option<Amount>,
    #[column(label = "Собівартість")]
    cost: Option<Amount>,
    #[column(label = "Валовий прибуток")]
    profit: Option<Amount>,
    #[column(label = "Рентабельність, %")]
    margin: Option<Amount>,
}

/// The report totals over all items, zeros kept.
#[derive(ReportTotals, Debug, Default, Clone)]
#[totals(of = GrossProfitRow)]
struct GrossProfitTotals {
    qty: Option<Qty>,
    revenue: Option<Amount>,
    returns: Option<Amount>,
    cost: Option<Amount>,
    profit: Option<Amount>,
    margin: Option<Amount>,
}

/// A turnover cell: a zero is blank.
fn flow<T: ColumnZero>(v: T) -> Option<T> {
    (!v.is_zero_value()).then_some(v)
}

/// A value whose zero shows as a blank cell in a turnover column.
trait ColumnZero: Copy {
    fn is_zero_value(&self) -> bool;
}

impl ColumnZero for Amount {
    fn is_zero_value(&self) -> bool {
        self.is_zero()
    }
}

impl ColumnZero for Qty {
    fn is_zero_value(&self) -> bool {
        self.is_zero()
    }
}

/// The item's unit name (`кг`), or empty if it has no unit.
fn unit_of(ctx: &ReadCtx<'_>, item: &Id) -> Result<String> {
    Ok(match ctx.catalog_item_opt(item)? {
        Some(it) => match it.data.read(ItemData::F.unit)? {
            Some(u) => ctx.repr(&u.id().to_string())?,
            None => String::new(),
        },
        None => String::new(),
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Figures {
    pub qty: Qty,
    pub revenue: Amount,
    pub returns: Amount,
    pub cost: Amount,
}

impl Figures {
    pub fn profit(&self) -> Amount {
        self.revenue - self.returns - self.cost
    }

    /// Gross margin in percent of net revenue (revenue − returns); zero without revenue.
    pub fn margin(&self) -> Amount {
        let net = self.revenue - self.returns;
        if net.is_zero() {
            return Amount::ZERO;
        }
        Amount::new(self.profit().decimal() * Decimal::from(100) / net.decimal())
    }

    fn add(&mut self, o: &Figures) {
        self.qty += o.qty;
        self.revenue += o.revenue;
        self.returns += o.returns;
        self.cost += o.cost;
    }

    /// The row of these figures, named `name` (zeros blank).
    fn row(&self, name: String, unit: Option<String>) -> GrossProfitRow {
        GrossProfitRow {
            name,
            unit,
            qty: flow(self.qty),
            revenue: flow(self.revenue),
            returns: flow(self.returns),
            cost: flow(self.cost),
            profit: flow(self.profit()),
            margin: flow(self.margin()),
        }
    }

    /// These figures as totals (zeros kept).
    fn totals(&self) -> GrossProfitTotals {
        GrossProfitTotals {
            qty: Some(self.qty),
            revenue: Some(self.revenue),
            returns: Some(self.returns),
            cost: Some(self.cost),
            profit: Some(self.profit()),
            margin: Some(self.margin()),
        }
    }
}

/// The figures of a document by item; `None` for the entries that name no item.
type ByItem = BTreeMap<Option<Id>, Figures>;

/// A document of the report.
struct Booked {
    id: Id,
    moment: Moment,
    figures: ByItem,
}

/// The documents of the report and the cost that belongs to no buyer.
struct Others {
    documents: Vec<Booked>,
    /// With a counterparty chosen: the cost of the documents that sell nothing.
    without_buyer: Amount,
}

/// Classifies both sides of an entry on 70 and 90: adds its amount to the figures of the items they
/// name.
fn classify(chart: &Chart, e: &GlEntry, out: &mut ByItem) -> Result<()> {
    for (account, subs, signed) in [(&e.dr, &e.dr_sub, e.amount), (&e.cr, &e.cr_sub, -e.amount)] {
        let returns = chart.is_under(account, acc::REVENUE_DEDUCTIONS.code());
        let revenue = !returns
            && chart.is_under(account, acc::SALES_REVENUE.code())
            && !chart.is_under(account, acc::REINSURANCE.code());
        let cost = chart.is_under(account, acc::COST_OF_SALES.code());
        if !(returns || revenue || cost) {
            continue;
        }

        // The analytics of 70, 704 and 90 is a reference to an item (the chart, `(Option<Item>,)`).
        // Blank means the entry is not by item. A text that is not an id means damaged books and is
        // an error, not «not by item», which would move the sum to another row.
        let item = stored_id(
            subs[0].as_deref(),
            "аналітика рахунку «Номенклатура» проводки",
        )?;
        let fig = out.entry(item).or_default();
        if returns {
            fig.returns += signed;
        } else if revenue {
            fig.revenue -= signed;
        } else {
            fig.cost += signed;
        }
    }
    Ok(())
}

/// Revenue (712) and cost (943) of materials and low-value items in a sale or a return. The revenue
/// and primary cost entries are spread over the rows of such items by their amounts without VAT; a
/// costing entry goes to the row of its request (line = row + 1).
fn other_current_assets(
    ctx: &ReadCtx<'_>,
    chart: &Chart,
    doc: &Document,
    entries: &[StoredGlEntry],
    out: &mut ByItem,
) -> Result<()> {
    let (items, weights) = materials(ctx, doc)?;
    if items.iter().all(Option::is_none) {
        return Ok(());
    }

    let (mut revenue, mut spread_cost) = (Amount::ZERO, Amount::ZERO);
    for e in entries {
        let (dr, cr, a) = (&e.entry.dr, &e.entry.cr, e.entry.amount);
        if chart.is_under(cr, acc::OTHER_CURRENT_ASSET_SALES_INCOME.code()) {
            revenue += a;
        }
        if chart.is_under(dr, acc::OTHER_CURRENT_ASSET_SALES_INCOME.code()) {
            revenue -= a;
        }
        if chart.is_under(dr, acc::COST_OF_MATERIALS_SOLD.code()) {
            match usize::try_from(e.line_no - 1)
                // saturate: a costing entry of line 0 (the header) is spread over the items, like
                // an entry with no line
                .ok()
                .filter(|_| e.source == COSTING)
                .and_then(|i| items.get(i).copied().flatten())
            {
                Some(item) => out.entry(Some(item)).or_default().cost += a,
                None => spread_cost += a,
            }
        }
        if chart.is_under(cr, acc::COST_OF_MATERIALS_SOLD.code()) {
            spread_cost -= a;
        }
    }

    let spread = |total: Amount| -> Result<Vec<Amount>> {
        if total.is_zero() || weights.iter().all(|w| w.is_zero()) {
            return Ok(vec![Amount::ZERO; weights.len()]);
        }
        Ok(Amount::allocate(total, &weights)?)
    };
    let is_return = takes_back(doc);
    for ((item, r), c) in items.iter().zip(spread(revenue)?).zip(spread(spread_cost)?) {
        if item.is_none() {
            continue;
        }
        let fig = out.entry(*item).or_default();
        if is_return {
            fig.returns -= r;
        } else {
            fig.revenue += r;
        }
        fig.cost += c;
    }
    Ok(())
}

/// The revenue of the services on 713 and 719, whose analytics is an income item: spread by the
/// amounts without VAT over the rows of the services that the entries on 70 do not name. The kopecks
/// of the VAT of an advance (Дт 641 Кт 719) are no revenue of a service.
fn services_on_other_income(
    chart: &Chart,
    doc: &Document,
    entries: &[StoredGlEntry],
    out: &mut ByItem,
) -> Result<()> {
    let of_service = |account: &str| {
        [
            acc::OPERATING_LEASE_INCOME.code(),
            acc::OTHER_OPERATING_INCOME_ITEMS.code(),
        ]
        .iter()
        .any(|a| chart.is_under(account, a))
    };
    let mut revenue = Amount::ZERO;
    for StoredGlEntry { entry: e, .. } in entries {
        if of_service(&e.cr) && !chart.is_under(&e.dr, acc::TAXES.code()) {
            revenue += e.amount;
        }
        if of_service(&e.dr) {
            revenue -= e.amount;
        }
    }
    if revenue.is_zero() {
        return Ok(());
    }

    let mut rows = Vec::new();
    for row in doc.rows(SERVICES) {
        let Some(item) = row.read(GoodsRow::F.item)?.map(|r| r.id()) else {
            continue;
        };
        let on_sales = out
            .get(&Some(item))
            .is_some_and(|f| !f.revenue.is_zero() || !f.returns.is_zero());
        if !on_sales {
            rows.push((item, net_of(row)?.decimal()));
        }
    }
    let mut weights: Vec<_> = rows.iter().map(|(_, w)| *w).collect();
    if weights.iter().all(|w| w.is_zero()) {
        weights = vec![Decimal::ONE; rows.len()];
    }
    if rows.is_empty() {
        out.entry(None).or_default().revenue += revenue;
        return Ok(());
    }

    for ((item, _), part) in rows.iter().zip(Amount::allocate(revenue, &weights)?) {
        out.entry(Some(*item)).or_default().revenue += part;
    }
    Ok(())
}

/// The amount of a row without VAT, as a number in the currency of the contract: a weight. The rows
/// of a sale, a return and an adjustment have three structures, so the row is read by its keys.
fn net_of(row: &Row) -> Result<Amount> {
    Ok(row.get_amount("total")? - row.get_amount("vat")?)
}

/// The materials and low-value items of the rows of a document, each with its amount without VAT;
/// a row of another item is `None` with a zero.
fn materials(ctx: &ReadCtx<'_>, doc: &Document) -> Result<(Vec<Option<Id>>, Vec<Decimal>)> {
    let rows = doc.rows(GOODS);
    let mut items = Vec::with_capacity(rows.len());
    let mut weights = Vec::with_capacity(rows.len());
    for row in rows {
        let item = row.read(GoodsRow::F.item)?.map(|r| r.id());
        let other = match item {
            Some(id) => match ctx.catalog_item_opt(&id)? {
                Some(it) => matches!(ItemKind::of(&it)?, ItemKind::Material | ItemKind::LowValue),
                None => false,
            },
            None => false,
        };
        let net = if other { net_of(row)? } else { Amount::ZERO };
        items.push(item.filter(|_| other));
        weights.push(net.decimal());
    }
    Ok((items, weights))
}

/// Whether the document lowers a sale: a return or an adjustment.
fn takes_back(doc: &Document) -> bool {
    doc.doc_type == CUSTOMER_RETURN || doc.doc_type == SALES_ADJUSTMENT
}

impl Report for GrossProfitReport {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(CODE, TITLE)
            .keywords(&[
                "маржа",
                "прибуток від продажу",
                "продажі",
                "продали",
                "виручка",
                "собівартість",
                "кількість проданого",
            ])
            .params(GrossProfitParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: GrossProfitParams = read(params)?;
        let (from, to) = p.period.range()?;
        let scope = Scope {
            ctx,
            chart: ctx.chart()?,
            org: p.period.org(),
            from,
            to,
            counterparty: p.counterparty.map(|c| c.id()),
        };
        let (mut documents, seen) = scope.sales()?;
        let others = scope.others(&seen)?;
        documents.extend(others.documents);
        documents.sort_by_key(|d| d.moment);

        // Item → document → figures.
        let mut by_item: BTreeMap<Option<Id>, Vec<(Id, Figures)>> = BTreeMap::new();
        for doc in documents {
            for (item, f) in doc.figures {
                by_item.entry(item).or_default().push((doc.id, f));
            }
        }

        let mut result =
            ReportResult::new(TITLE, period_subtitle(from, to), GrossProfitRow::columns());
        let mut total = Figures::default();
        let mut rows: Vec<(String, ReportRow)> = Vec::new();
        for (item, docs) in by_item {
            let name = match &item {
                Some(id) => ctx.names().get(&id.to_string()),
                None => NO_ITEM.to_string(),
            };
            let (row, item_total) = item_row(ctx, &name, item.as_ref(), docs)?;
            total.add(&item_total);
            rows.push((name, row));
        }
        rows.sort_by_cached_key(|(name, _)| module_sdk_ledger::catalog::uk_sort_key(name));
        result.rows = rows.into_iter().map(|(_, r)| r).collect();
        result.set_totals(&total.totals());
        if !others.without_buyer.is_zero() {
            result.notice(Notice::new(
                TradeNotice::GrossProfitCostWithoutBuyer,
                format!(
                    "Собівартість {} грн цього періоду не належить жодному покупцеві, тому тут її немає: її записали документи без продажу (витрати на доставку після продажу, зміна ціни придбання, закриття місяця). Повну собівартість показує звіт без відбору за контрагентом.",
                    format::amount(others.without_buyer)
                ),
            ));
        }
        Ok(result)
    }
}

/// What the report reads: the organization, the period and the buyer.
struct Scope<'a> {
    ctx: &'a ReadCtx<'a>,
    chart: Chart,
    org: Id,
    from: Date,
    to: Date,
    counterparty: Option<Id>,
}

/// The documents the report has seen while it read the sales.
struct Seen {
    /// The sales, the returns and the adjustments of the report.
    sales: BTreeSet<Id>,
    /// Every document of the chosen counterparty; `None` without a counterparty.
    of_buyer: Option<BTreeSet<Id>>,
}

impl Scope<'_> {
    /// The posted sales, returns and adjustments of the period.
    fn sales(&self) -> Result<(Vec<Booked>, Seen)> {
        let docs = self.ctx.all_documents(&DocFilter {
            org: Some(self.org),
            // The documents of a buyer are read whole: another module's sale to it counts too.
            types: match self.counterparty {
                Some(_) => None,
                None => Some(SALES.map(String::from).to_vec()),
            },
            from: Some(self.from),
            to: Some(self.to),
            status: Some(DocStatus::Posted),
            counterparty: self.counterparty,
            ascending: true,
            ..Default::default()
        })?;
        let of_buyer = self
            .counterparty
            .map(|_| docs.iter().map(|d| d.id).collect());

        let mut booked = Vec::new();
        for doc in docs.iter().filter(|d| is_sale(d)) {
            booked.push(Booked {
                id: doc.id,
                moment: doc.moment(),
                figures: self.figures(doc)?,
            });
        }
        let sales = booked.iter().map(|d| d.id).collect();
        Ok((booked, Seen { sales, of_buyer }))
    }

    /// The figures of a sale by item: the amounts from its entries, the quantities from its rows.
    fn figures(&self, doc: &Document) -> Result<ByItem> {
        let mut figs = ByItem::new();
        let entries = self.ctx.recorder_entries(&doc.id)?;
        for e in &entries {
            classify(&self.chart, &e.entry, &mut figs)?;
        }
        other_current_assets(self.ctx, &self.chart, doc, &entries, &mut figs)?;
        services_on_other_income(&self.chart, doc, &entries, &mut figs)?;

        let f = AdjustmentGoodsRow::F;
        let qty_at = |row: &Row, field| -> Result<Qty> {
            // saturate: a missing quantity in a saved row reads as zero (the lenient reading)
            Ok(row.read(field)?.unwrap_or(Qty::ZERO))
        };
        for table in [GOODS, SERVICES] {
            for row in doc.rows(table) {
                let Some(item) = row.read(GoodsRow::F.item)? else {
                    continue;
                };
                let q = qty_at(row, f.qty)?;
                // An adjustment changes the volume of services only (after − before).
                figs.entry(Some(item.id())).or_default().qty += if doc.doc_type == SALES_ADJUSTMENT
                {
                    q - qty_at(row, f.qty_before)?
                } else if takes_back(doc) {
                    -q
                } else {
                    q
                };
            }
        }
        Ok(figs)
    }

    /// The other documents that wrote revenue or a cost of sales in the period.
    fn others(&self, seen: &Seen) -> Result<Others> {
        let mut out = Others {
            documents: Vec::new(),
            without_buyer: Amount::ZERO,
        };
        for (id, entries) in self.other_entries(&seen.sales)? {
            let sells = entries
                .iter()
                .any(|e| self.touches(e, &[acc::SALES_REVENUE.code(), OTHER_SALES]));
            let figures = self.other_figures(&entries, sells)?;
            match &seen.of_buyer {
                Some(of_buyer) if sells && !of_buyer.contains(&id) => continue,
                // A sale of another buyer, at a zero price: it has a buyer, but no revenue.
                Some(_) if !sells && is_sale(&self.ctx.document(&id)?) => continue,
                Some(_) if !sells => {
                    out.without_buyer += figures.values().map(|f| f.cost).sum::<Amount>();
                    continue;
                }
                Some(_) | None => {}
            }

            if let Some(first) = entries.first().filter(|_| !figures.is_empty()) {
                out.documents.push(Booked {
                    id,
                    moment: first.moment,
                    figures,
                });
            }
        }
        Ok(out)
    }

    /// The entries of the period on 70, 90, 712 and 943 by document, but for `sales` and for those
    /// that close the accounts to 79.
    fn other_entries(&self, sales: &BTreeSet<Id>) -> Result<BTreeMap<Id, Vec<StoredGlEntry>>> {
        let mut read = BTreeSet::new();
        let mut out: BTreeMap<Id, Vec<StoredGlEntry>> = BTreeMap::new();
        for account in [
            acc::SALES_REVENUE.code(),
            acc::COST_OF_SALES.code(),
            OTHER_SALES,
            acc::COST_OF_MATERIALS_SOLD.code(),
        ] {
            let entries = self
                .ctx
                .account_entries(&self.org, account, self.from, self.to, None)?;
            for e in entries {
                let closes = self.touches(&e, &[acc::FINANCIAL_RESULTS.code()]);
                if !closes && !sales.contains(&e.recorder_id) && read.insert(e.id) {
                    out.entry(e.recorder_id).or_default().push(e);
                }
            }
        }
        Ok(out)
    }

    /// Whether a side of the entry is one of the accounts.
    fn touches(&self, e: &StoredGlEntry, accounts: &[&str]) -> bool {
        accounts
            .iter()
            .any(|a| self.chart.is_under(&e.entry.dr, a) || self.chart.is_under(&e.entry.cr, a))
    }

    /// The figures of a document that is not a sale of this module: by the items its entries name.
    fn other_figures(&self, entries: &[StoredGlEntry], sells: bool) -> Result<ByItem> {
        let mut figs = ByItem::new();
        // The revenue 712 names no item, so its document would show a cost without a revenue.
        let materials = !entries.iter().any(|e| self.touches(e, &[OTHER_SALES]));
        for StoredGlEntry { entry: e, .. } in entries {
            classify(&self.chart, e, &mut figs)?;
            if materials {
                self.material_cost(e, &mut figs)?;
            }
            // The quantity sold is that of the goods written off; a later share of the cost, or a
            // variance of the closing, sells nothing more.
            if !sells {
                continue;
            }
            for (account, subs, qty) in [
                (&e.dr, &e.dr_sub, e.dr_qty),
                (&e.cr, &e.cr_sub, e.cr_qty.map(|q| -q)),
            ] {
                if let Some(q) = qty
                    && self.chart.is_under(account, acc::COST_OF_SALES.code())
                {
                    let item = stored_id(subs[0].as_deref(), "аналітика рахунку 90 проводки")?;
                    figs.entry(item).or_default().qty += q;
                }
            }
        }
        figs.retain(|_, f| *f != Figures::default());
        Ok(figs)
    }

    /// The cost of materials sold (943): the item is that of the stock on the other side.
    fn material_cost(&self, e: &GlEntry, out: &mut ByItem) -> Result<()> {
        for (account, (stock, subs), signed) in [
            (&e.dr, (&e.cr, &e.cr_sub), e.amount),
            (&e.cr, (&e.dr, &e.dr_sub), -e.amount),
        ] {
            if !self
                .chart
                .is_under(account, acc::COST_OF_MATERIALS_SOLD.code())
            {
                continue;
            }
            let slot = self
                .chart
                .get(stock)
                .and_then(|a| a.subconto_index(Item::CODE));
            let Some(sub) = slot.and_then(|i| subs.get(i)) else {
                continue;
            };
            let item = stored_id(sub.as_deref(), "аналітика рахунку запасів проводки")?;
            out.entry(item).or_default().cost += signed;
        }
        Ok(())
    }
}

/// The revenue from materials and low-value items, whose analytics is not an item.
const OTHER_SALES: &str = acc::OTHER_CURRENT_ASSET_SALES_INCOME.code();

/// Whether the document is a sale, a return or an adjustment of this module.
fn is_sale(doc: &Document) -> bool {
    SALES.contains(&doc.doc_type.as_str())
}

/// The row of an item with its documents, and its figures.
fn item_row(
    ctx: &ReadCtx<'_>,
    name: &str,
    item: Option<&Id>,
    docs: Vec<(Id, Figures)>,
) -> Result<(ReportRow, Figures)> {
    let c = GrossProfitRow::F;
    // A document row leads to its document from all these cells, but only the name looks like a
    // link.
    let drilled = [
        c.qty.name(),
        c.revenue.name(),
        c.returns.name(),
        c.cost.name(),
        c.profit.name(),
    ];
    let mut total = Figures::default();
    let mut children = Vec::new();
    for (doc, f) in docs {
        total.add(&f);
        let title = ctx.repr(&doc.to_string())?;
        children.push(ReportRow::of(1, &f.row(title, None)).drill_row(
            c.name.name(),
            &drilled,
            &Drill::document(doc),
        ));
    }

    let unit = item.map(|i| unit_of(ctx, i)).transpose()?;
    let mut row = ReportRow::of(0, &total.row(name.to_string(), unit)).style(RowStyle::Group);
    row.children = children;
    Ok((row, total))
}

#[cfg(test)]
mod tests {
    use super::*;
    use module_sdk_ledger::testing::amount;

    #[test]
    fn profit_and_margin() {
        let f = Figures {
            qty: Qty::from_int(3),
            revenue: amount("1000"),
            returns: amount("200"),
            cost: amount("500"),
        };
        // 1000 − 200 − 500 = 300; 300 / 800 = 37.5 %
        assert_eq!(f.profit(), amount("300"));
        assert_eq!(f.margin(), amount("37.50"));
        assert_eq!(Figures::default().margin(), Amount::ZERO);
    }
}
