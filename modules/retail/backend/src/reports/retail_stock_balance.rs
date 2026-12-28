//! «Залишки в магазинах» `retail.stock_balance`: the goods of the stores on a
//! date with their cost; a store at sale prices also shows the sale value and the markup of the
//! goods on hand. The cost of the report is the balance of 281 and the other stock accounts of the
//! stores at cost plus 282 − 285 of the stores at sale prices.

use module_sdk_ledger::acc;
use module_sdk_ledger::catalog::uk_sort_key;
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::ColumnKey;
use module_sdk_ledger::typed::{DocFields, FieldSet, Ref, ReportParams};

use super::{GOODS_REPORT, StoreDateParams, account_card, store_params, stores_of, sub};
use crate::documents::common::scope_of;
use crate::model::catalogs::Store;
use crate::model::policy::RetailPolicy;
use crate::model::scope::Scope;
use crate::queries::markup::markup_on_hand;
use crate::queries::stock::{NegativePosition, cost_balances, negative_positions, stock_balances};

/// Code of «Залишки в магазинах».
pub const STOCK_BALANCE: &str = "retail.stock_balance";

/// «Залишки в магазинах».
pub struct StockBalance;

const NAME: ColumnKey<String> = ColumnKey::flow("name");
const QTY: ColumnKey<Qty> = ColumnKey::flow("qty");
const PRICE: ColumnKey<Price> = ColumnKey::flow("price");
const SALE: ColumnKey<Amount> = ColumnKey::flow("sale");
const MARKUP: ColumnKey<Amount> = ColumnKey::flow("markup");
const COST: ColumnKey<Amount> = ColumnKey::flow("cost");

/// The report totals.
#[derive(DocFields, Debug, Clone, PartialEq)]
struct BalanceTotals {
    #[field(no_meta)]
    sale: Option<Amount>,
    #[field(no_meta)]
    markup: Option<Amount>,
    #[field(no_meta)]
    cost: Option<Amount>,
}

/// The goods of an item in a store; an amount-only store has one row without an item.
struct Position {
    name: String,
    item: Option<Ref<Item>>,
    qty: Qty,
    sale: Amount,
}

/// The goods of a store on the date: its row with those of the goods, and the sums.
struct StoreStock {
    group: ReportRow,
    sale: Amount,
    markup: Amount,
    cost: Amount,
}

/// The state of the stores on a date.
struct StateOn<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    org: Id,
    date: Date,
    year_start: Date,
    /// «Лише від'ємні залишки» takes the positions of the signal «Від'ємні залишки в магазинах» on
    /// the date, by the same rule.
    negative: Option<Vec<NegativePosition>>,
}

impl StateOn<'_, '_> {
    fn at(&self) -> MomentBound {
        MomentBound::end_of_day(self.date)
    }

    /// The goods of a store, by name.
    fn positions(&self, store: &Store) -> Result<Vec<Position>> {
        let names = self.ctx.names();
        let shown = |item: Option<Ref<Item>>| {
            self.negative
                .as_ref()
                .is_none_or(|only| only.iter().any(|n| n.key() == (store.warehouse, item)))
        };
        let mut positions: Vec<Position> =
            stock_balances(self.ctx, &self.org, store.warehouse, self.at())?
                .into_iter()
                .filter(|(_, balance)| !balance.qty.is_zero() || !balance.sale.is_zero())
                .filter(|(item, _)| shown(*item))
                .map(|(item, balance)| Position {
                    name: match item {
                        Some(item) => names.get(&item.to_string()),
                        None => "Товари (сумовий облік)".into(),
                    },
                    item,
                    qty: balance.qty,
                    sale: balance.sale,
                })
                .collect();
        positions.sort_by_cached_key(|position| uk_sort_key(&position.name));
        Ok(positions)
    }

    /// The markup of the positions on hand, not the 285 balance, which inside an unclosed month
    /// still holds the markup of the goods sold. It is per item when 285 is kept per item;
    /// otherwise the store's markup is allocated to the rows by sale value, so that they add up.
    fn markups(&self, store: &Store, positions: &[Position]) -> Result<Vec<Amount>> {
        let policy = RetailPolicy::for_org(self.ctx, &self.org, self.date)?;
        let on_hand = |scope: &Scope| {
            markup_on_hand(
                self.ctx,
                &self.org,
                scope,
                self.date,
                self.at(),
                policy.avg_percent_rounding,
            )
        };
        if policy.per_item(store.item_accounting) {
            return positions
                .iter()
                .map(|position| match position.item {
                    Some(_) => on_hand(&scope_of(store, &policy, position.item)),
                    None => Ok(Amount::ZERO),
                })
                .collect();
        }

        let of_store = on_hand(&Scope::store(store.warehouse))?;
        let weights: Vec<_> = positions
            .iter()
            .map(|position| position.sale.max_of(Amount::ZERO).decimal())
            .collect();
        if weights.iter().all(|weight| weight.is_zero()) {
            return Ok(vec![Amount::ZERO; positions.len()]);
        }
        Ok(Amount::allocate(of_store, &weights)?)
    }

    fn row(&self, store: &Store, position: &Position, markup: Amount) -> ReportRow {
        let mut row = ReportRow::new(1)
            .put(&NAME, &position.name)
            .put(&QTY, &position.qty)
            .put(&SALE, &position.sale)
            .put(&MARKUP, &markup)
            .put(&COST, &(position.sale - markup));
        let price = position.sale.unit_price(position.qty);
        if let Some(price) = price.filter(|_| position.qty.is_positive()) {
            row = row.put(&PRICE, &price);
        }
        // The subconto of 282 are the item and the warehouse of the store.
        let mut subs = serde_json::Map::new();
        subs.insert("sub2".into(), Value::String(store.warehouse.to_string()));
        if let Some(item) = position.item {
            subs.insert("sub1".into(), Value::String(item.to_string()));
        }
        row.drill(
            SALE.key(),
            self.card(acc::GOODS_IN_RETAIL.code(), Value::Object(subs)),
        )
    }

    fn store_row(&self, store: &Store, sale: Amount, markup: Amount) -> ReportRow {
        ReportRow::new(0)
            .style(RowStyle::Group)
            .put(&NAME, &store.name)
            .put(&SALE, &sale)
            .put(&MARKUP, &markup)
            .put(&COST, &(sale - markup))
            .drill(
                NAME.key(),
                Drill::report(
                    GOODS_REPORT,
                    store_params(&self.org, self.year_start, self.date, store),
                ),
            )
            .drill(
                MARKUP.key(),
                self.card(acc::TRADE_MARKUP.code(), sub(1, &store.warehouse)),
            )
    }

    /// The goods of a store at sale prices.
    fn at_sale_prices(&self, store: &Store) -> Result<Option<StoreStock>> {
        let positions = self.positions(store)?;
        let markups = self.markups(store, &positions)?;
        if positions.is_empty() {
            return Ok(None);
        }
        let sale: Amount = positions.iter().map(|position| position.sale).sum();
        let markup: Amount = markups.iter().copied().sum();
        let mut group = self.store_row(store, sale, markup);
        for (position, markup) in positions.iter().zip(markups) {
            group = group.child(self.row(store, position, markup));
        }
        Ok(Some(StoreStock {
            group,
            sale,
            markup,
            cost: sale - markup,
        }))
    }

    /// The goods of a store at cost: they have no sale value in the books. «Від'ємні залишки в
    /// магазинах» counts the stores at sale prices only.
    fn at_cost(&self, store: &Store) -> Result<Option<StoreStock>> {
        if self.negative.is_some() {
            return Ok(None);
        }
        let names = self.ctx.names();
        let mut balances: Vec<_> = cost_balances(self.ctx, &self.org, store.warehouse, self.at())?
            .into_iter()
            .map(|balance| {
                let name = match balance.item {
                    Some(item) => names.get(&item.to_string()),
                    None => "Без номенклатури".into(),
                };
                (name, balance)
            })
            .collect();
        if balances.is_empty() {
            return Ok(None);
        }
        balances.sort_by_cached_key(|(name, _)| uk_sort_key(name));

        let cost: Amount = balances.iter().map(|(_, balance)| balance.cost).sum();
        let mut group = ReportRow::new(0)
            .style(RowStyle::Group)
            .put(&NAME, &store.name)
            .put(&COST, &cost);
        for (name, balance) in &balances {
            let mut row = ReportRow::new(1)
                .put(&NAME, name)
                .put(&QTY, &balance.qty)
                .put(&COST, &balance.cost);
            let card = balance.item.and_then(|item| {
                module_sdk_ledger::stock::stock_card(
                    self.ctx.app(),
                    &self.org,
                    self.year_start,
                    self.date,
                    &store.warehouse.to_string(),
                    &item.to_string(),
                )
            });
            if let Some(card) = card {
                row = row.drill(COST.key(), card);
            }
            group = group.child(row);
        }
        Ok(Some(StoreStock {
            group,
            sale: Amount::ZERO,
            markup: Amount::ZERO,
            cost,
        }))
    }

    fn card(&self, account: &str, subs: Value) -> Drill {
        account_card(&self.org, self.year_start, self.date, account, subs)
    }
}

impl Report for StockBalance {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(STOCK_BALANCE, "Залишки в магазинах").params(StoreDateParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p = StoreDateParams::from_params(params)?;
        let org = p.org.id();
        let date = p.date;
        let mut r = ReportResult::new(
            "Залишки в магазинах",
            format!("на {}", module_sdk_ledger::kernel::format_date_ua(date)),
            vec![
                NAME.column("Магазин / товар"),
                QTY.column("Кількість"),
                PRICE.column("Роздрібна ціна"),
                SALE.column("Продажна вартість"),
                MARKUP.column("Торгова націнка"),
                COST.column("Собівартість"),
            ],
        );
        let state = StateOn {
            ctx,
            org,
            date,
            year_start: module_sdk_ledger::kernel::dates::first_day_of_year(date),
            negative: if p.negative_only {
                Some(negative_positions(ctx, &org, date)?)
            } else {
                None
            },
        };
        let (mut sale, mut markup, mut cost) = (Amount::ZERO, Amount::ZERO, Amount::ZERO);
        for store in stores_of(ctx, &org, p.store)? {
            let stock = if store.at_sale_prices {
                state.at_sale_prices(&store)?
            } else {
                state.at_cost(&store)?
            };
            let Some(stock) = stock else { continue };
            r.rows.push(stock.group);
            sale += stock.sale;
            markup += stock.markup;
            cost += stock.cost;
        }
        BalanceTotals {
            sale: Some(sale),
            markup: Some(markup),
            cost: Some(cost),
        }
        .write(&mut r.totals);
        Ok(r)
    }
}
