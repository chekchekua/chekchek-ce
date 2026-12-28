//! «Залишки товарів» (`inventory.stock_balance`): quantity and cost by warehouse and item, optionally by
//! batch (the FIFO layers of the costing state), with drill-down to `inventory.stock_card`.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::core_catalogs::{Item, ItemData, Warehouse};
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::ItemMethods;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::{
    FieldSet, Ref, ReportParams, ReportRow as TypedReportRow, ReportRowValues, TypedRow,
};

use super::stock_card::{STOCK_CARD, card_params};
use super::{flow, stock_filter, stock_item_param};
use crate::domain::costing::StockKey;
use crate::queries::costing_state::state_before;
use crate::queries::negative_stock::negative_positions;

/// Code of the report.
pub const STOCK_BALANCE: &str = "inventory.stock_balance";

/// The parameters of «Залишки товарів».
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct StockBalanceParams {
    #[field(label = "Організація")]
    pub org: Ref<Organization>,
    #[field(label = "На дату")]
    pub date: NaiveDate,
    #[field(label = "Склад")]
    pub warehouse: Option<Ref<Warehouse>>,
    #[field(label = "Номенклатура", meta = stock_item_param)]
    pub item: Option<Ref<Item>>,
    #[field(label = "За партіями (ФІФО)")]
    pub by_batch: bool,
    #[field(
        label = "Лише від'ємні залишки",
        hint = "Номенклатура на складах із залишком менше нуля — ті самі позиції, що показник «Від'ємні залишки»"
    )]
    pub negative_only: bool,
}

/// A row of «Залишки товарів»: a warehouse, an item of it or a batch of the item.
#[derive(TypedReportRow, Default)]
struct BalanceLine {
    #[column(label = "Склад / номенклатура")]
    name: String,
    #[column(label = "Од.")]
    unit: Option<String>,
    #[column(label = "Кількість")]
    qty: Option<Qty>,
    #[column(label = "Сума")]
    amount: Option<Amount>,
    /// The unit cost of a positive balance.
    #[column(label = "Собівартість од.")]
    price: Option<Price>,
}

impl BalanceLine {
    /// The row at the level `level` with its cells.
    fn row(&self, level: u32) -> ReportRow {
        ReportRow {
            cells: self.cells(),
            ..ReportRow::new(level)
        }
    }
}

/// The unit cost of a balance, shown only for a positive quantity.
fn price_of(amount: Amount, qty: Qty) -> Option<Price> {
    amount.unit_price(qty).filter(|_| qty.is_positive())
}

fn unit_name(ctx: &ReadCtx<'_>, item: &str) -> Result<String> {
    let Ok(id) = Id::parse(item) else {
        return Ok(String::new());
    };
    Ok(match ctx.catalog_item_opt(&id)? {
        Some(it) => match it.data.read(ItemData::F.unit)? {
            Some(u) => ctx.repr(&u.id().to_string())?,
            None => String::new(),
        },
        None => String::new(),
    })
}

/// Display name of a batch of the `stock` register: the title of its document; «Без партії» for
/// an empty one.
fn batch_label(
    ctx: &ReadCtx<'_>,
    names: &module_sdk_ledger::Names<'_>,
    batch: &str,
) -> Result<String> {
    if batch.is_empty() {
        return Ok(NO_BATCH.to_string());
    }
    Ok(match Id::parse(batch) {
        Ok(id) => ctx.document_title(&id)?.unwrap_or_else(|| names.get(batch)),
        Err(_) => batch.to_string(),
    })
}

/// Name of the stock without a batch.
const NO_BATCH: &str = "Без партії";

/// Balance of an item by batch: `(display name, batch id)` → `(qty, amount)`.
type Batches = BTreeMap<(String, String), (Qty, Amount)>;

/// Splits the balance of one item into batches by the costing state at the end of `date`: FIFO
/// layers (the batch of a layer, or «Без партії» for a layer formed after a switch from the average
/// method and for an uncovered shortage), or one row without a batch under the average method. The
/// register's `batch` dimension cannot show this: after a receipt with a batch (an opening balance,
/// a FIFO month) the average method issues without one, so the register keeps the receipt's batch
/// positive and a negative remainder without a batch. Returns `None` (keep the register rows) if
/// the state does not add up to the register balance.
fn batches_of_state(
    ctx: &ReadCtx<'_>,
    org: &Id,
    warehouse: Ref<Warehouse>,
    item: Ref<Item>,
    date: NaiveDate,
    method: InventoryMethod,
    register: &Batches,
) -> Result<Option<Batches>> {
    let state = state_before(
        ctx,
        org,
        &StockKey::new(warehouse, item),
        Moment::end_of(date),
        None,
    )?;
    let qty: Qty = register.values().map(|v| v.0).sum();
    let amount: Amount = register.values().map(|v| v.1).sum();
    if state.qty() != qty || state.amount() != amount {
        return Ok(None);
    }
    let names = ctx.names();
    let mut out = Batches::new();
    let mut add = |batch: String, q: Qty, a: Amount| -> Result<()> {
        if q.is_zero() && a.is_zero() {
            return Ok(());
        }
        let e = out
            .entry((batch_label(ctx, &names, &batch)?, batch))
            .or_default();
        e.0 += q;
        e.1 += a;
        Ok(())
    };
    if method == InventoryMethod::Average {
        add(String::new(), qty, amount)?;
    } else {
        for l in &state.layers {
            // saturate: a layer without a batch groups under the blank batch
            add(l.batch.clone().unwrap_or_default(), l.qty, l.amount)?;
        }
        // The open shortages and an amount without units belong to no batch.
        let short_qty: Qty = state.short.iter().map(|s| s.qty).sum();
        let short_amount: Amount = state.short.iter().map(|s| s.amount).sum();
        add(String::new(), -short_qty, state.residue - short_amount)?;
    }
    Ok(Some(out))
}

/// «Залишки товарів».
pub struct StockBalance;

impl Report for StockBalance {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(STOCK_BALANCE, "Залишки товарів").params(StockBalanceParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p = StockBalanceParams::from_params(params)?;
        let mut stock = read_stock(ctx, &p)?;
        if p.by_batch {
            split_by_state(ctx, &p, &mut stock)?;
        }

        let mut result = ReportResult::new(
            "Залишки товарів",
            format!("на {}", module_sdk_ledger::kernel::format_date_ua(p.date)),
            BalanceLine::columns(),
        );
        let mut total = Amount::ZERO;
        for ((_, warehouse), items) in stock {
            let (row, amount) = warehouse_row(ctx, &p, &warehouse, items)?;
            total += amount;
            result.rows.push(row);
        }
        result.totals.write(BalanceLine::F.amount, total);
        Ok(result)
    }
}

/// The balances by warehouse, item and batch, ordered by the display names.
type Stock = BTreeMap<(String, String), BTreeMap<(String, String), Batches>>;

/// The balances of the register at the end of the date.
fn read_stock(ctx: &ReadCtx<'_>, p: &StockBalanceParams) -> Result<Stock> {
    let org = p.org.id();
    let s = StockRecord::F;
    let group: &[&str] = if p.by_batch {
        &[s.warehouse.name(), s.item.name(), s.batch.name()]
    } else {
        &[s.warehouse.name(), s.item.name()]
    };
    let rows = ctx.balance(
        StockRecord::CODE,
        &org,
        MomentBound::end_of_day(p.date),
        &stock_filter(p.warehouse, p.item),
        group,
    )?;
    // «Лише від'ємні залишки» keeps the positions of the signal «Від'ємні залишки» on the date, by
    // the same rule.
    let negative = if p.negative_only {
        Some(negative_positions(ctx, &org, p.date)?)
    } else {
        None
    };

    let names = ctx.names();
    let mut stock = Stock::new();
    for r in &rows {
        if let Some(only) = &negative {
            let key = (
                r.ref_id(s.warehouse)?.map(Ref::new),
                r.ref_id(s.item)?.map(Ref::new),
            );
            if !only.iter().any(|n| n.key() == key) {
                continue;
            }
        }
        // saturate: stock without a warehouse, an item or a batch is one row of its own, blank
        let dim = |name: &str| r.dim(name).unwrap_or_default().to_string();
        let (warehouse, item) = (dim(s.warehouse.name()), dim(s.item.name()));
        let batch = dim(s.batch.name());
        let batch_name = batch_label(ctx, &names, &batch)?;
        let balance = stock
            .entry((names.sort_key(&warehouse), warehouse))
            .or_default()
            .entry((names.sort_key(&item), item))
            .or_default()
            .entry((batch_name, batch))
            .or_default();
        balance.0 += r.qty(s.qty.name())?;
        balance.1 += r.amount(s.amount.name())?;
    }
    Ok(stock)
}

/// Replaces the batches of the register with those of the costing state ([`batches_of_state`]).
fn split_by_state(ctx: &ReadCtx<'_>, p: &StockBalanceParams, stock: &mut Stock) -> Result<()> {
    let org = p.org.id();
    let methods = ItemMethods::on(ctx, &org, p.date)?;
    for ((_, warehouse), items) in stock.iter_mut() {
        for ((_, item), batches) in items.iter_mut() {
            let (Some(warehouse), Some(item)) = (warehouse_of(warehouse)?, item_of(item)?) else {
                continue;
            };
            let method = methods.of_item(ctx, item)?;
            let of_state = batches_of_state(ctx, &org, warehouse, item, p.date, method, batches)?;
            if let Some(of_state) = of_state {
                *batches = of_state;
            }
        }
        // An item with nothing left in all its batches together is not shown, the same as without
        // batches.
        items.retain(|_, b| b.values().any(|(q, a)| !q.is_zero() || !a.is_zero()));
    }
    stock.retain(|_, items| !items.is_empty());
    Ok(())
}

fn warehouse_of(stored: &str) -> Result<Option<Ref<Warehouse>>> {
    Ok(module_sdk_ledger::stored_id(Some(stored), "вимір «Склад» регістра")?.map(Ref::new))
}

fn item_of(stored: &str) -> Result<Option<Ref<Item>>> {
    Ok(module_sdk_ledger::stored_id(Some(stored), "вимір «Номенклатура» регістра")?.map(Ref::new))
}

/// The drill to the stock card from the start of the year of the report.
fn stock_card(
    p: &StockBalanceParams,
    warehouse: Option<Ref<Warehouse>>,
    item: Option<Ref<Item>>,
) -> Drill {
    let year_start = dates::first_day_of_year(p.date);
    Drill::report(
        STOCK_CARD,
        card_params(&p.org.id(), year_start, p.date, warehouse, item),
    )
}

/// The row of a warehouse with the rows of its items, and the amount of its stock.
fn warehouse_row(
    ctx: &ReadCtx<'_>,
    p: &StockBalanceParams,
    warehouse: &str,
    items: BTreeMap<(String, String), Batches>,
) -> Result<(ReportRow, Amount)> {
    let id = warehouse_of(warehouse)?;
    let mut total = Amount::ZERO;
    let mut children = Vec::with_capacity(items.len());
    for ((_, item), batches) in items {
        total += batches.values().map(|v| v.1).sum();
        children.push(item_row(ctx, p, id, &item, batches)?);
    }

    let c = BalanceLine::F;
    let mut row = BalanceLine {
        name: ctx.names().get(warehouse),
        amount: flow(total),
        ..BalanceLine::default()
    }
    .row(0)
    .style(RowStyle::Group)
    .drill_cells(&[c.name.name(), c.amount.name()], &stock_card(p, id, None));
    row.children = children;
    Ok((row, total))
}

/// The row of an item, with the rows of its batches if the report shows them.
fn item_row(
    ctx: &ReadCtx<'_>,
    p: &StockBalanceParams,
    warehouse: Option<Ref<Warehouse>>,
    item: &str,
    batches: Batches,
) -> Result<ReportRow> {
    let c = BalanceLine::F;
    let unit = unit_name(ctx, item)?;
    let line = |name: String, qty: Qty, amount: Amount| BalanceLine {
        name,
        unit: Some(unit.clone()),
        qty: flow(qty),
        amount: flow(amount),
        price: price_of(amount, qty),
    };

    let mut row = line(
        ctx.names().get(item),
        batches.values().map(|v| v.0).sum(),
        batches.values().map(|v| v.1).sum(),
    )
    .row(1)
    .drill_cells(
        &[c.name.name(), c.qty.name(), c.amount.name()],
        &stock_card(p, warehouse, item_of(item)?),
    );
    if !p.by_batch {
        return Ok(row);
    }
    for ((name, batch), (qty, amount)) in batches {
        let mut of_batch = line(name, qty, amount).row(2);
        if let Ok(id) = Id::parse(&batch)
            && ctx.document_opt(&id)?.is_some()
        {
            of_batch = of_batch.drill(c.name.name(), Drill::document(id));
        }
        row = row.child(of_batch);
    }
    Ok(row)
}
