//! «Відомість руху ПММ за місцями зберігання» (`fuel.movement`): the opening balance, receipts,
//! issues and closing balance of fuel by places (fuel stores, coupons, cards, tanks) from the
//! register `stock`, with the norm and the consumption above it for tanks; the drill-down opens the
//! stock card (`module_sdk_ledger::stock::stock_card`, the report of the module that keeps it).
//!
//! Only fuel is included: items whose stock account is 203 «Паливо» or a sub-account of it
//! (Інструкція № 291), so the total of the statement is the balance of 203 at the fuel places. The
//! spare parts, tyres and filters a carrier keeps in the same garage (207 «Запасні частини») are
//! not fuel and stay in «Залишки товарів».

use std::collections::BTreeMap;

use module_sdk_ledger::PolicyReadExt;
use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{ItemData, STOCK_ITEM_KINDS};
use module_sdk_ledger::kinds::{Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::PeriodParams;
use module_sdk_ledger::report::params::read;
use module_sdk_ledger::report::period_subtitle;
use module_sdk_ledger::stock::StockAccounts;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::{
    FieldSet, Kind, Ref, ReportParams, ReportRow as TypedReportRow, ReportRowValues, ResourceValue,
    TypedRow,
};

use super::fuel_waybill_journal::flow;
use super::qty;
use crate::documents::waybill::WaybillHeader;
use crate::model::catalogs::FuelPlace;
use crate::model::catalogs::warehouse::fuel_place_of;
use crate::queries::waybills::posted_waybills;

/// The parameters: the period, a place, a fuel and a kind of place.
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct FuelMovementParams {
    #[field(flatten)]
    pub period: PeriodParams,
    #[field(label = "Місце зберігання")]
    pub place: Option<Ref<Warehouse>>,
    #[field(
        label = "Пальне",
        choice(
            ChoiceParam::values(ItemData::F.kind.name(), STOCK_ITEM_KINDS)
                .soft()
                .message("«{value}» — послуга, її не обліковують на складі")
        )
    )]
    pub item: Option<Ref<Item>>,
    #[field(label = "Вид місця")]
    pub place_kind: Option<FuelPlace>,
}

/// A row of the statement: a fuel at a place.
#[derive(TypedReportRow, Debug, Clone, PartialEq)]
pub struct MovementRow {
    #[column(label = "Місце зберігання")]
    pub place: String,
    #[column(label = "Вид місця")]
    pub place_kind: FuelPlace,
    #[column(label = "Пальне")]
    pub item: String,
    // The balances are states, shown at zero too.
    #[column(label = "Залишок на початок, л", state)]
    pub open_qty: Qty,
    #[column(label = "Залишок на початок, грн", state)]
    pub open_amount: Amount,
    #[column(label = "Надійшло, л")]
    pub in_qty: Option<Qty>,
    #[column(label = "Надійшло, грн")]
    pub in_amount: Option<Amount>,
    #[column(label = "Витрачено, л")]
    pub out_qty: Option<Qty>,
    #[column(label = "Витрачено, грн")]
    pub out_amount: Option<Amount>,
    #[column(label = "Залишок на кінець, л", state)]
    pub close_qty: Qty,
    #[column(label = "Залишок на кінець, грн", state)]
    pub close_amount: Amount,
    #[column(label = "За нормою, л")]
    pub norm_qty: Option<Qty>,
    #[column(label = "Перевитрата, л")]
    pub over_norm_qty: Option<Qty>,
}

/// The movement of a fuel at a place in the period.
#[derive(Debug, Clone, Copy, Default)]
struct Line {
    open_qty: Qty,
    open_amount: Amount,
    in_qty: Qty,
    in_amount: Amount,
    out_qty: Qty,
    out_amount: Amount,
}

impl Line {
    fn close_qty(&self) -> Qty {
        self.open_qty + self.in_qty - self.out_qty
    }

    fn close_amount(&self) -> Amount {
        self.open_amount + self.in_amount - self.out_amount
    }

    /// Whether the fuel neither was at the place nor moved through it in the period.
    fn is_empty(&self) -> bool {
        [self.open_qty, self.in_qty, self.out_qty, self.close_qty()]
            .iter()
            .all(|q| q.is_zero())
            && self.open_amount.is_zero()
            && self.close_amount().is_zero()
    }
}

/// A flow cell of an amount: zero is left blank.
fn flow_amount(a: Amount) -> Option<Amount> {
    (!a.is_zero()).then_some(a)
}

/// Whether the items of the stock register are fuel: their stock account under the policy at the
/// end of the period is 203 «Паливо» or below it (the item's own `stockAccount`, or the account of
/// its kind — `module_sdk_ledger::stock::item_accounts`).
struct FuelItems<'c, 'a> {
    ctx: &'c ReadCtx<'a>,
    chart: module_sdk_ledger::Chart,
    accounts: StockAccounts,
    known: BTreeMap<String, bool>,
}

impl<'c, 'a> FuelItems<'c, 'a> {
    fn new(ctx: &'c ReadCtx<'a>, org: &Id, date: Date) -> Result<Self> {
        Ok(FuelItems {
            ctx,
            chart: ctx.chart()?,
            accounts: StockAccounts::new(ctx.policy(org, date)?),
            known: BTreeMap::new(),
        })
    }

    fn is_fuel(&mut self, item: &str) -> Result<bool> {
        if let Some(f) = self.known.get(item) {
            return Ok(*f);
        }
        // The item of the register `stock` is the id of a catalog item. Another value is damaged
        // data, which is reported rather than dropped from the statement.
        let id = item.parse::<Id>().map_err(|e| {
            Error::internal(format!(
                "регістр залишків: номенклатура «{item}» не є посиланням ({e})"
            ))
        })?;
        let account = self.accounts.of(self.ctx, &id)?;
        let fuel = self.chart.is_under(&account, acc::FUEL.code());
        self.known.insert(item.to_string(), fuel);
        Ok(fuel)
    }
}

/// «Відомість руху ПММ за місцями зберігання».
pub struct FuelMovement;

impl Report for FuelMovement {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of("fuel.movement", "Відомість руху ПММ за місцями зберігання")
            .params(FuelMovementParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: FuelMovementParams = read(params)?;
        let org = p.period.org();
        let (from, to) = p.period.range()?;
        let places = places(ctx, &p)?;
        let lines = lines(ctx, &p, &places)?;
        let by_waybills = tank_norms(ctx, &org, from, to)?;

        let mut result = ReportResult::new(
            "Відомість руху ПММ за місцями зберігання",
            period_subtitle(from, to),
            MovementRow::columns(),
        );
        let f = MovementRow::F;
        let names = ctx.names();
        let mut total = Line::default();
        for (key, line) in lines {
            let Some(place) = places.get(&key.place) else {
                continue;
            };
            if line.is_empty() {
                continue;
            }
            let norm = match place.kind {
                // A tank without a waybill in the period has no norm.
                FuelPlace::Tank => by_waybills.get(&key.place).copied(),
                FuelPlace::Store | FuelPlace::Coupons | FuelPlace::Card => None,
            };
            let row = MovementRow {
                place: place.name.clone(),
                place_kind: place.kind,
                item: names.get(&key.item),
                open_qty: line.open_qty,
                open_amount: line.open_amount,
                in_qty: flow(line.in_qty),
                in_amount: flow_amount(line.in_amount),
                out_qty: flow(line.out_qty),
                out_amount: flow_amount(line.out_amount),
                close_qty: line.close_qty(),
                close_amount: line.close_amount(),
                norm_qty: norm.and_then(|n| flow(n.norm)),
                over_norm_qty: norm.and_then(|n| flow(n.over)),
            };
            // Links the row to the card of the fuel at the place: the report of the module that
            // keeps it.
            let mut out = ReportRow::of(0, &row);
            let card = module_sdk_ledger::stock::stock_card(
                ctx.app(),
                &org,
                from,
                to,
                &key.place,
                &key.item,
            );
            if let Some(drill) = card {
                out = out.drill_cells(&[f.place.name(), f.in_qty.name(), f.out_qty.name()], &drill);
            }
            result.rows.push(out);
            total.open_amount += line.open_amount;
            total.in_amount += line.in_amount;
            total.out_amount += line.out_amount;
        }
        // Litres of different fuels are not added up.
        result.totals.write(f.open_amount, total.open_amount);
        result.totals.write(f.in_amount, total.in_amount);
        result.totals.write(f.out_amount, total.out_amount);
        result.totals.write(f.close_amount, total.close_amount());
        Ok(result)
    }
}

/// A place of the statement.
struct Place {
    name: String,
    kind: FuelPlace,
}

/// The fuel places the parameters choose, by the id of the warehouse. Warehouses are not
/// organization-scoped (a catalog of the tenant).
fn places(ctx: &ReadCtx<'_>, p: &FuelMovementParams) -> Result<BTreeMap<String, Place>> {
    let mut places = BTreeMap::new();
    for warehouse in ctx.catalog_items(Warehouse::CODE, None)? {
        let Some(kind) = fuel_place_of(&warehouse)? else {
            continue;
        };
        if p.place_kind.is_some_and(|want| want != kind)
            || p.place.is_some_and(|want| want.id() != warehouse.id)
        {
            continue;
        }
        places.insert(
            warehouse.id.to_string(),
            Place {
                name: warehouse.name,
                kind,
            },
        );
    }
    Ok(places)
}

/// The key of a line in the order of the statement: by the name of the place, then of the fuel.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct LineKey {
    place_name: String,
    item_name: String,
    /// The ids, as the register keeps them.
    place: String,
    item: String,
}

/// The movement of the fuel at `places` from the register `stock`.
fn lines(
    ctx: &ReadCtx<'_>,
    p: &FuelMovementParams,
    places: &BTreeMap<String, Place>,
) -> Result<BTreeMap<LineKey, Line>> {
    let org = p.period.org();
    let (from, to) = p.period.range()?;
    let s = StockRecord::F;
    let dims = [s.warehouse.name(), s.item.name()];
    let filter = DimFilter::new().eq_opt(s.item.name(), p.item.map(|r| r.id()));
    let opening = ctx.balance(
        StockRecord::CODE,
        &org,
        MomentBound::start_of_day(from),
        &filter,
        &dims,
    )?;
    let turnovers = ctx.turnovers(
        StockRecord::CODE,
        &org,
        from,
        to,
        &filter,
        &dims,
        Periodicity::None,
    )?;

    let names = ctx.names();
    let mut fuel = FuelItems::new(ctx, &org, to)?;
    let mut key_of = |place: Option<&str>, item: Option<&str>| -> Result<Option<LineKey>> {
        let (Some(place), Some(item)) = (place, item) else {
            return Ok(None);
        };
        if !fuel.is_fuel(item)? {
            return Ok(None);
        }
        Ok(places.get(place).map(|p| LineKey {
            place_name: module_sdk_ledger::catalog::uk_sort_key(&p.name),
            item_name: names.sort_key(item),
            place: place.to_string(),
            item: item.to_string(),
        }))
    };
    let qty_of = |row: &RegRow| <Qty as ResourceValue>::get(row, s.qty.name());
    let amount_of = |row: &RegRow| <Amount as ResourceValue>::get(row, s.amount.name());
    let mut lines: BTreeMap<LineKey, Line> = BTreeMap::new();
    for row in &opening {
        if let Some(key) = key_of(row.dim(dims[0]), row.dim(dims[1]))? {
            let line = lines.entry(key).or_default();
            line.open_qty += qty_of(row)?;
            line.open_amount += amount_of(row)?;
        }
    }
    for t in &turnovers {
        if let Some(key) = key_of(t.dim(dims[0]), t.dim(dims[1]))? {
            let line = lines.entry(key).or_default();
            line.in_qty += qty_of(&t.receipt)?;
            line.in_amount += amount_of(&t.receipt)?;
            line.out_qty += qty_of(&t.expense)?;
            line.out_amount += amount_of(&t.expense)?;
        }
    }
    Ok(lines)
}

/// The litres by the norm and above it of a tank.
#[derive(Clone, Copy, Default)]
struct TankNorm {
    norm: Qty,
    over: Qty,
}

/// The norms of the tanks from the waybills of the period, by the id of the tank.
fn tank_norms(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<BTreeMap<String, TankNorm>> {
    let mut norms: BTreeMap<String, TankNorm> = BTreeMap::new();
    for waybill in posted_waybills(ctx, org, from, Some(to), None)? {
        let header = WaybillHeader::read_draft(&waybill.header).strict()?;
        if let Some(tank) = header.tank {
            let entry = norms.entry(tank.id().to_string()).or_default();
            entry.norm += qty(header.norm_qty);
            entry.over += qty(header.over_norm_qty);
        }
    }
    Ok(norms)
}
