//! «Роздрібні продажі за товарами» `retail.sales_analysis`: the revenue, sale value and cost of the
//! goods sold by store and item. The net income is the revenue less the indirect taxes that the price
//! includes: the VAT and the retail excise (НП(С)БО 15 п. 6.1). Before the month is closed, the cost
//! is an estimate at the current average percentage.

use std::cell::OnceCell;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::catalog::uk_sort_key;
use module_sdk_ledger::core_catalogs::ItemKind;
use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::{ColumnKey, period_subtitle};
use module_sdk_ledger::typed::{DocFields, FieldSet, Ref, RegisterRecord, ReportParams};

use super::{StorePeriodParams, Z_JOURNAL, account_card, store_params, stores_of, sub};
use crate::documents::common::{item_info, scope_of};
use crate::model::catalogs::Store;
use crate::model::policy::RetailPolicy;
use crate::model::scope::Scope;
use crate::queries::markup::own_entries;
use crate::queries::month_markup::{markup_row, month_calc};
use crate::registers::{RetailExciseRecord, RetailSalesRecord};

/// Code of «Роздрібні продажі за товарами».
pub const SALES_ANALYSIS: &str = "retail.sales_analysis";

/// «Роздрібні продажі за товарами»: before the month is closed the cost is an
/// estimate at the current average percentage.
pub struct SalesAnalysis;

const NAME: ColumnKey<String> = ColumnKey::flow("name");
const QTY: ColumnKey<Qty> = ColumnKey::flow("qty");
const GROSS: ColumnKey<Amount> = ColumnKey::flow("gross");
const VAT: ColumnKey<Amount> = ColumnKey::flow("vat");
const EXCISE: ColumnKey<Amount> = ColumnKey::flow("excise");
const NET: ColumnKey<Amount> = ColumnKey::flow("net");
const SALE: ColumnKey<Amount> = ColumnKey::flow("sale");
const COST: ColumnKey<Amount> = ColumnKey::flow("cost");
const PROFIT: ColumnKey<Amount> = ColumnKey::flow("profit");
const STATUS: ColumnKey<String> = ColumnKey::flow("status");

/// The report totals.
#[derive(DocFields, Debug, Clone, PartialEq)]
struct SalesTotals {
    #[field(no_meta)]
    gross: Option<Amount>,
    #[field(no_meta)]
    vat: Option<Amount>,
    #[field(no_meta)]
    excise: Option<Amount>,
    #[field(no_meta)]
    net: Option<Amount>,
    #[field(no_meta)]
    sale: Option<Amount>,
    #[field(no_meta)]
    cost: Option<Amount>,
    #[field(no_meta)]
    profit: Option<Amount>,
    /// The cost of a month not closed yet is an estimate.
    #[field(no_meta)]
    estimate: Option<bool>,
}

#[derive(Debug, Default, Clone, Copy)]
struct SalesRow {
    qty: Qty,
    gross: Amount,
    vat: Amount,
    excise: Amount,
    sale: Amount,
    cost: Amount,
}

impl SalesRow {
    fn add(&mut self, other: SalesRow) {
        self.qty += other.qty;
        self.gross += other.gross;
        self.vat += other.vat;
        self.excise += other.excise;
        self.sale += other.sale;
        self.cost += other.cost;
    }

    /// The net income: neither the VAT nor the retail excise is the income of the shop.
    fn net(&self) -> Amount {
        self.gross - self.vat - self.excise
    }

    fn profit(&self) -> Amount {
        self.net() - self.cost
    }

    fn put(&self, name: &String, row: ReportRow) -> ReportRow {
        row.put(&NAME, name)
            .put(&QTY, &self.qty)
            .put(&GROSS, &self.gross)
            .put(&VAT, &self.vat)
            .put(&EXCISE, &self.excise)
            .put(&NET, &self.net())
            .put(&SALE, &self.sale)
            .put(&COST, &self.cost)
            .put(&PROFIT, &self.profit())
    }
}

/// An item of the goods sold; none in a store without item accounting.
type SoldItem = Option<Ref<Item>>;

/// The sales of a store in the period.
#[derive(Default)]
struct StoreSales {
    by_item: BTreeMap<SoldItem, SalesRow>,
    /// The accounting sale value by month: the markup percentage is that of the month.
    sale_by_month: BTreeMap<(Period, SoldItem), Amount>,
    /// The Z-reports of the store.
    reports: BTreeSet<Id>,
}

/// The markup written off on an item in a month.
#[derive(Clone, Copy, Default)]
struct MarkupShare {
    markup: Amount,
    /// The sale value of the item in the whole month.
    month_sale: Amount,
}

impl MarkupShare {
    /// The part of the markup on the `sale` of the item in the report period: a period that covers
    /// only part of the month takes it pro rata.
    fn of(self, sale: Amount) -> Amount {
        if sale == self.month_sale {
            return self.markup;
        }
        // Computes the pro rata share with the product first, because the order decides the last
        // kopeck.
        (self.markup.exact() * sale.exact())
            .checked_div(self.month_sale.exact())
            // saturate: a month with no sales: no share
            .unwrap_or(Exact::ZERO)
            .round(Rounding::Kopeck)
    }
}

/// The markup of a scope for a month by its items.
struct ScopeMarkup {
    /// Whether the closing has written the markup off.
    closed: bool,
    shares: BTreeMap<SoldItem, MarkupShare>,
}

/// The organization and the period of the report.
struct Sales<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    org: Id,
    from: Date,
    to: Date,
    /// The cost of sales of the period, read for the first store at cost.
    costs: OnceCell<CostOfSales>,
}

/// The cost of sales (901, 902) by document and item, less that of the returns.
type CostOfSales = BTreeMap<Id, Vec<(Id, Amount)>>;

impl Sales<'_, '_> {
    fn of_store(&self, store: &Store) -> Result<StoreSales> {
        let movements = self.ctx.movements(
            &MovementQuery::new(RetailSalesRecord::CODE, self.org)
                .filter(DimFilter::new().dim(RetailSalesRecord::F.warehouse, &store.warehouse))
                .after(MomentBound::start_of_day(self.from))
                .through(MomentBound::end_of_day(self.to)),
        )?;
        let mut sales = StoreSales::default();
        for movement in &movements {
            let record = RetailSalesRecord::from_reg_row(&movement.row)?;
            let is_return = movement.sign < 0;
            sales.reports.insert(movement.recorder_id);
            let signed = |amount: Amount| if is_return { -amount } else { amount };
            let row = SalesRow {
                qty: if is_return { -record.qty } else { record.qty },
                gross: signed(record.gross),
                vat: signed(record.vat),
                excise: Amount::ZERO,
                sale: signed(record.sale),
                cost: Amount::ZERO,
            };
            sales.by_item.entry(record.item).or_default().add(row);
            *sales
                .sale_by_month
                .entry((Period::of(movement.moment.date), record.item))
                .or_default() += row.sale;
        }

        self.add_excise(store, &mut sales)?;
        Ok(sales)
    }

    /// The retail excise of the Z-reports of a store. The register has the excise of the write-offs
    /// too, which is not taken off the revenue.
    fn add_excise(&self, store: &Store, sales: &mut StoreSales) -> Result<()> {
        let movements = self.ctx.movements(
            &MovementQuery::new(RetailExciseRecord::CODE, self.org)
                .filter(DimFilter::new().dim(RetailExciseRecord::F.warehouse, &store.warehouse))
                .after(MomentBound::start_of_day(self.from))
                .through(MomentBound::end_of_day(self.to)),
        )?;
        for movement in &movements {
            if !sales.reports.contains(&movement.recorder_id) {
                continue;
            }

            let record = RetailExciseRecord::from_reg_row(&movement.row)?;
            let row = sales.by_item.entry(record.item).or_default();
            if movement.sign < 0 {
                row.excise -= record.excise;
            } else {
                row.excise += record.excise;
            }
        }
        Ok(())
    }

    /// Adds the cost of the goods of a store at sale prices: their sale value less the markup.
    /// Returns whether the cost of any month is an estimate.
    ///
    /// The markup of a scope for the month is allocated between its items by their realized sale
    /// value over the whole month, exactly as the closing step writes it off
    /// (`closing::write_off`), so for a closed month the cost of an item and of the store equals
    /// 902 to the kopeck.
    fn add_cost_at_sale_prices(&self, store: &Store, sales: &mut StoreSales) -> Result<bool> {
        let mut estimate = false;
        let mut markups: BTreeMap<(Period, SoldItem), ScopeMarkup> = BTreeMap::new();
        for ((month, item), sale) in &sales.sale_by_month {
            let policy = RetailPolicy::for_org(self.ctx, &self.org, month.last_day())?;
            let scope = scope_of(store, &policy, *item);
            let markup = match markups.entry((*month, scope.item)) {
                Entry::Occupied(known) => known.into_mut(),
                Entry::Vacant(slot) => slot.insert(self.markup_of(&scope, &policy, *month)?),
            };
            estimate |= !markup.closed;
            // saturate: an item not sold in the month has no share
            let share = markup.shares.get(item).copied().unwrap_or_default();
            if let Some(row) = sales.by_item.get_mut(item) {
                row.cost += *sale - share.of(*sale);
            }
        }
        Ok(estimate)
    }

    fn markup_of(
        &self,
        scope: &Scope,
        policy: &RetailPolicy,
        month: Period,
    ) -> Result<ScopeMarkup> {
        let (ctx, org) = (self.ctx, &self.org);
        let own = own_entries(ctx, org, month)?;
        let row = markup_row(ctx, org, scope, policy, month, &own)?;
        let calc = month_calc(ctx, org, scope, policy, month, &own)?;
        let sold: Vec<(SoldItem, Amount)> = calc
            .realized
            .iter()
            .filter(|(_, sale)| !sale.is_zero())
            .map(|(item, sale)| (*item, *sale))
            .collect();
        let mut shares = BTreeMap::new();
        if !sold.is_empty() && !row.written_off.is_zero() {
            // The weights: the realized sale values of the items.
            let weights: Vec<_> = sold.iter().map(|(_, sale)| sale.decimal()).collect();
            let parts = Amount::allocate(row.written_off, &weights)
                .map_err(|e| Error::internal(e.to_string()))?;
            for ((item, month_sale), markup) in sold.into_iter().zip(parts) {
                shares.insert(item, MarkupShare { markup, month_sale });
            }
        }
        Ok(ScopeMarkup {
            closed: row.closed,
            shares,
        })
    }

    /// Adds the cost of the goods of a store at cost: what the costing wrote off by the Z-reports
    /// of the store, so that the store has no cost of another one or of a wholesale invoice.
    fn add_cost_at_cost(&self, sales: &mut StoreSales) -> Result<()> {
        let costs = match self.costs.get() {
            Some(costs) => costs,
            None => {
                let read = self.cost_of_sales()?;
                self.costs.get_or_init(|| read)
            }
        };
        for (item, cost) in sales
            .reports
            .iter()
            .filter_map(|id| costs.get(id))
            .flatten()
        {
            if let Some(row) = sales.by_item.get_mut(&Some(Ref::new(*item))) {
                row.cost += *cost;
            }
        }
        Ok(())
    }

    fn cost_of_sales(&self) -> Result<CostOfSales> {
        let mut costs = CostOfSales::new();
        for account in [
            acc::COST_OF_GOODS_SOLD.code(),
            acc::COST_OF_FINISHED_GOODS_SOLD.code(),
        ] {
            let entries = self.ctx.gl_entries(&EntryQuery {
                org: Some(self.org),
                from: Some(self.from),
                to: Some(self.to),
                account: Some(account.into()),
                ..Default::default()
            })?;
            for stored in &entries {
                let entry = &stored.entry;
                let sides = [
                    (&entry.dr, &entry.dr_sub, entry.amount),
                    (&entry.cr, &entry.cr_sub, -entry.amount),
                ];
                for (code, subs, amount) in sides {
                    let Some(item) = subs[0].as_deref().filter(|_| code.starts_with(account))
                    else {
                        continue;
                    };
                    costs
                        .entry(stored.recorder_id)
                        .or_default()
                        .push((item.parse()?, amount));
                }
            }
        }
        Ok(costs)
    }

    /// The card of the account that the Z-report posts the revenue of an item to.
    fn revenue_card(&self, policy: &RetailPolicy, item: Ref<Item>) -> Result<Drill> {
        let info = item_info(self.ctx, item)?;
        let revenue = if info.own_product() {
            acc::REVENUE_FINISHED_GOODS.code()
        } else if info.kind == ItemKind::Service {
            policy.services_revenue_account()
        } else {
            policy.revenue_account()
        };
        Ok(account_card(
            &self.org,
            self.from,
            self.to,
            revenue,
            sub(1, &item),
        ))
    }
}

impl Report for SalesAnalysis {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(SALES_ANALYSIS, "Роздрібні продажі за товарами")
            .params(StorePeriodParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p = StorePeriodParams::from_params(params)?;
        let org = p.period.org();
        let (from, to) = p.period.range()?;
        let mut r = ReportResult::new(
            "Роздрібні продажі за товарами",
            period_subtitle(from, to),
            vec![
                NAME.column("Магазин / товар"),
                QTY.column("Кількість"),
                GROSS.column("Виручка з ПДВ"),
                VAT.column("ПДВ"),
                EXCISE.column("Акцизний податок"),
                NET.column("Чистий дохід"),
                SALE.column("Облікова вартість"),
                COST.column("Собівартість"),
                PROFIT.column("Валовий прибуток"),
                STATUS.column("Стан собівартості"),
            ],
        );
        let names = ctx.names();
        let sales = Sales {
            ctx,
            org,
            from,
            to,
            costs: OnceCell::new(),
        };
        let mut total = SalesRow::default();
        let mut estimate_any = false;
        for store in stores_of(ctx, &org, p.store)? {
            let mut of_store = sales.of_store(&store)?;
            let estimate = if store.at_sale_prices {
                sales.add_cost_at_sale_prices(&store, &mut of_store)?
            } else {
                sales.add_cost_at_cost(&mut of_store)?;
                false
            };
            estimate_any |= estimate;
            if of_store.by_item.is_empty() {
                continue;
            }

            let mut items: Vec<(String, SoldItem, SalesRow)> = of_store
                .by_item
                .into_iter()
                .map(|(item, row)| {
                    let name = match item {
                        Some(item) => names.get(&item.to_string()),
                        None => "Без номенклатури".into(),
                    };
                    (name, item, row)
                })
                .collect();
            items.sort_by_cached_key(|(name, _, _)| uk_sort_key(name));
            let policy = RetailPolicy::for_org(ctx, &org, to)?;
            let status = if estimate { "оцінка" } else { "" };
            let mut store_total = SalesRow::default();
            let mut children = Vec::new();
            for (name, item, sold) in items {
                store_total.add(sold);
                let mut row = sold
                    .put(&name, ReportRow::new(1))
                    .put(&STATUS, &status.to_string());
                if let Some(item) = item {
                    row = row.drill(GROSS.key(), sales.revenue_card(&policy, item)?);
                }
                children.push(row);
            }
            let mut group = store_total
                .put(&store.name, ReportRow::new(0).style(RowStyle::Group))
                .drill(
                    GROSS.key(),
                    Drill::report(Z_JOURNAL, store_params(&org, from, to, &store)),
                );
            for child in children {
                group = group.child(child);
            }
            r.rows.push(group);
            total.add(store_total);
        }
        SalesTotals {
            gross: Some(total.gross),
            vat: Some(total.vat),
            excise: Some(total.excise),
            net: Some(total.net()),
            sale: Some(total.sale),
            cost: Some(total.cost),
            profit: Some(total.profit()),
            estimate: None,
        }
        .write(&mut r.totals);
        // Written even when `false`: the typed write of a boolean leaves a blank key blank.
        r.totals.insert(
            SalesTotals::F.estimate.name().to_string(),
            Value::Bool(estimate_any),
        );
        Ok(r)
    }
}
