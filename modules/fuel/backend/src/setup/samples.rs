//! Sample documents of the module for the print samples (`ledgerd print-samples`, the server test
//! `every_print_form_prints_on_the_demo_year`).
//!
//! The demo year has no vehicles. The builder adds, in December of the demo year, a fuel store with
//! diesel and petrol, a car and a truck with their tanks, a norm order, a waybill of each vehicle
//! (the truck one above the norm) and the write-off act of the month. Catalog items get the suffix
//! «(зразок)»; the server runs the builder in a savepoint it rolls back. Every call goes through
//! the RPC methods the clients use; the cards and the documents are written through their
//! structures.

use module_sdk_ledger::kernel;
use module_sdk_ledger::print::samples;
use module_sdk_ledger::typed::TableSet;
use module_sdk_ledger::vat::VatRate;
use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::CostAddress;
use module_sdk_ledger::core_catalogs::{
    IncomeItem, ItemData, ItemKind, Unit, VehicleData, VehicleFuel, VehicleType, WarehouseData,
    WarehouseKind,
};
use module_sdk_ledger::core_docs::{EntryLine, ManualOperation, ManualOperationTables};
use module_sdk_ledger::kernel::{Month, Percent, Year};
use module_sdk_ledger::kinds::{Employee, ExpenseItem, Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Kind, Link, Ref, SubcontoValue, Tables, TypedRow};
use rust_decimal_macros::dec;
use serde::Serialize;

use crate::documents::fuel_norm_order::{CoefficientLine, NormLine, NormOrderHeader};
use crate::documents::fuel_writeoff_act::{ActHeader, ActLine, ActTables};
use crate::documents::waybill::{RefuelLine, RouteLine, WaybillHeader};
use crate::documents::{fuel_norm_order as norm_order, fuel_writeoff_act as act, waybill};
use crate::domain::coefficients::CoefficientCode;
use crate::domain::norms::{Celsius, Km, Odometer, PerHundredKm, PerHundredTkm, SegmentKind, Tkm};
use crate::model::catalogs::{FuelPlace, Vehicle, VehicleFuelData, WarehouseFuelData};

pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<samples::Samples>(samples::sample(
        &[norm_order::DOC_TYPE, waybill::DOC_TYPE, act::DOC_TYPE],
        build,
    ));
}

fn id_of(v: &Value) -> Result<Id> {
    v["id"]
        .as_str()
        // saturate(own_value): demo database: the id in the server's own answer; a missing id is
        // reported just below (ok_or_else)
        .and_then(|s| Id::parse(s).ok())
        .ok_or_else(|| Error::internal("зразок ПММ: немає id"))
}

/// The parameters of `catalog.save`: a new item.
#[derive(Serialize)]
struct CatalogSave<'a> {
    #[serde(rename = "type")]
    catalog_type: &'a str,
    item: NewItem<'a>,
}

/// A new item of `catalog.save`: its name and data.
#[derive(Serialize)]
struct NewItem<'a> {
    name: &'a str,
    data: Row,
}

/// A new document of `doc.save`.
#[derive(Serialize)]
struct NewDoc<'a> {
    #[serde(rename = "type")]
    doc_type: &'a str,
    org: Id,
    date: Date,
    comment: &'a str,
    header: Row,
    tables: Tables,
}

/// The parameters of `doc.save`.
#[derive(Serialize)]
struct DocSave<'a> {
    doc: NewDoc<'a>,
    post: bool,
}

/// The parameters of `fuel.tank.create`.
#[derive(Serialize)]
struct TankCreate {
    org: Id,
    /// The vehicle.
    id: Id,
}

/// Saves a card of the catalog `K` with its data (`catalog.save`).
fn card<K: Kind>(ctx: &mut WriteCtx<'_>, name: &str, data: Row) -> Result<Ref<K>> {
    let params = CatalogSave {
        catalog_type: K::CODE,
        item: NewItem { name, data },
    };
    let v = ctx.call_method("catalog.save", serde_json::to_value(params)?)?;
    Ok(Ref::new(id_of(&v)?))
}

/// The data of a card: the structures written one after another.
fn data(parts: &[&dyn Fn(&mut Row)]) -> Row {
    let mut row = Row::new();
    for p in parts {
        p(&mut row);
    }
    row
}

/// Posts a document (`doc.save {post: true}`).
fn post(
    ctx: &mut WriteCtx<'_>,
    ty: &str,
    org: Id,
    date: Date,
    comment: &str,
    header: Row,
    tables: Tables,
) -> Result<Id> {
    let doc = NewDoc {
        doc_type: ty,
        org,
        date,
        comment,
        header,
        tables,
    };
    let params = serde_json::to_value(DocSave { doc, post: true })?;
    id_of(&ctx.call_method("doc.save", params)?)
}

/// A row of a table part written field by field.
fn row(write: impl FnOnce(&mut Row)) -> Row {
    let mut r = Row::new();
    write(&mut r);
    r
}

/// Tables of a document by their identifiers.
fn tables(parts: Vec<(&'static str, Vec<Row>)>) -> Tables {
    parts
        .into_iter()
        .map(|(name, rows)| (name.to_string(), rows))
        .collect()
}

/// A fuel item: a material on 203 measured in litres.
fn fuel_item(ctx: &mut WriteCtx<'_>, name: &str, unit: Ref<Unit>) -> Result<Ref<Item>> {
    let item = ItemData {
        kind: ItemKind::Material,
        unit: Some(unit),
        stock_account: Some(acc::FUEL.account()),
        revenue_account: None,
        uktzed: Some("2710".into()),
        dkpp: None,
        imported: false,
        vat_rate: Some(VatRate::Twenty),
        vat_benefit_code: None,
        kzep: None,
        reduced_service: None,
        default_price: None,
        typical_price_currency: None,
        price_vat: None,
        sku: None,
        name_en: None,
        packaged: false,
    };
    card::<Item>(ctx, name, data(&[&|r| item.write(r)]))
}

/// A vehicle with fuel accounting.
fn vehicle(
    ctx: &mut WriteCtx<'_>,
    org: Id,
    name: &str,
    card_data: VehicleData,
    fuel: VehicleFuelData,
) -> Result<Ref<Vehicle>> {
    let mut d = data(&[&|r| card_data.write(r), &|r| fuel.write(r)]);
    d.insert("org".into(), Value::String(org.to_string()));
    card::<Vehicle>(ctx, name, d)
}

/// Builds the samples for `org` in December of `year`.
pub fn build(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<BTreeMap<String, Id>> {
    let december = Period::from_parts(
        Year::new(year).map_err(|e| Error::internal(e.to_string()))?,
        Month::DECEMBER,
    );
    let fuels = fuels(ctx)?;
    let store = fuel_store(ctx)?;
    let driver = first_employee(ctx, org)?;
    let sample = Sample {
        org,
        december,
        store,
        driver,
        car: car(ctx, org, fuels.petrol, driver)?,
        truck: truck(ctx, org, fuels.diesel, driver)?,
    };

    sample.open_tanks(ctx)?;
    sample.stock_the_store(ctx, &fuels)?;
    let order = sample.norm_order(ctx, year)?;
    let car_waybill = sample.car_waybill(ctx)?;
    let truck_waybill = sample.truck_waybill(ctx)?;
    let act = sample.writeoff_act(ctx, &[car_waybill, truck_waybill])?;

    Ok(BTreeMap::from([
        (norm_order::DOC_TYPE.to_string(), order),
        (waybill::DOC_TYPE.to_string(), car_waybill),
        (format!("{}#truck", waybill::DOC_TYPE), truck_waybill),
        (act::DOC_TYPE.to_string(), act),
    ]))
}

/// The fuel items of the samples.
struct Fuels {
    petrol: Ref<Item>,
    diesel: Ref<Item>,
}

fn fuels(ctx: &mut WriteCtx<'_>) -> Result<Fuels> {
    let litre = Ref::new(module_sdk_ledger::seeding::require_seeded(
        ctx,
        Unit::CODE,
        Unit::L.code(),
    )?);
    Ok(Fuels {
        petrol: fuel_item(ctx, "Бензин А-95 (зразок)", litre)?,
        diesel: fuel_item(ctx, "Паливо дизельне (зразок)", litre)?,
    })
}

fn fuel_store(ctx: &mut WriteCtx<'_>) -> Result<Ref<Warehouse>> {
    let warehouse = WarehouseData {
        kind: WarehouseKind::Wholesale,
        address: None,
        responsible: None,
    };
    let fuel = WarehouseFuelData {
        fuel_place: Some(FuelPlace::Store),
        vehicle: None,
    };
    card::<Warehouse>(
        ctx,
        "Склад ПММ (зразок)",
        data(&[&|r| warehouse.write(r), &|r| fuel.write(r)]),
    )
}

/// The driver of both vehicles.
fn first_employee(ctx: &WriteCtx<'_>, org: Id) -> Result<Ref<Employee>> {
    ctx.catalog_items(Employee::CODE, Some(&org))?
        .into_iter()
        .next()
        .map(|e| Ref::new(e.id))
        .ok_or_else(|| Error::business("зразок ПММ: в організації немає працівників"))
}

fn car(
    ctx: &mut WriteCtx<'_>,
    org: Id,
    petrol: Ref<Item>,
    driver: Ref<Employee>,
) -> Result<Ref<Vehicle>> {
    let card = VehicleData {
        vehicle_type: VehicleType::Car,
        reg_number: Some("АА 1234 ВВ".into()),
        vin: None,
        brand: None,
        model: Some("Седан 2.0".into()),
        manufacture_year: Some(2022),
        fuel_type: Some(VehicleFuel::Petrol),
        engine_cc: Some(2000),
        asset: None,
        expense: Some(CostAddress::by_kind(
            acc::ADMINISTRATIVE_EXPENSES.account(),
            [(ExpenseItem::CODE, None::<Ref<ExpenseItem>>)],
        )?),
    };
    let fuel = fuel_section(petrol, driver, 50, 45000);
    vehicle(ctx, org, "Легковий седан АА 1234 ВВ (зразок)", card, fuel)
}

fn truck(
    ctx: &mut WriteCtx<'_>,
    org: Id,
    diesel: Ref<Item>,
    driver: Ref<Employee>,
) -> Result<Ref<Vehicle>> {
    let delivery: Ref<ExpenseItem> = Ref::new(module_sdk_ledger::seeding::require_seeded(
        ctx,
        ExpenseItem::CODE,
        ExpenseItem::DELIVERY.code(),
    )?);
    let card = VehicleData {
        vehicle_type: VehicleType::Truck,
        reg_number: Some("АА 5678 ВВ".into()),
        vin: None,
        brand: None,
        model: Some("Бортовий 7,5 т".into()),
        manufacture_year: Some(2016),
        fuel_type: Some(VehicleFuel::Diesel),
        engine_cc: None,
        asset: None,
        expense: Some(CostAddress::by_kind(
            acc::SELLING_EXPENSES.account(),
            [(ExpenseItem::CODE, Some(delivery))],
        )?),
    };
    let fuel = fuel_section(diesel, driver, 200, 180_000);
    vehicle(
        ctx,
        org,
        "Вантажний бортовий АА 5678 ВВ (зразок)",
        card,
        fuel,
    )
}

/// The fuel fields of a vehicle's card.
fn fuel_section(
    item: Ref<Item>,
    driver: Ref<Employee>,
    capacity: i64,
    odometer: i64,
) -> VehicleFuelData {
    VehicleFuelData {
        fuel_accounting: true,
        fuel_item: Some(item),
        tank: None,
        tank_capacity: Some(Qty::from_int(capacity)),
        ownership: None,
        driver: Some(driver),
        odometer_start: Some(Odometer::from_int(odometer)),
        odometer_start_date: None,
    }
}

/// The cards the sample documents are written for.
struct Sample {
    org: Id,
    december: Period,
    store: Ref<Warehouse>,
    driver: Ref<Employee>,
    car: Ref<Vehicle>,
    truck: Ref<Vehicle>,
}

/// The figures of a waybill's header.
struct Journey {
    time_out: &'static str,
    time_in: &'static str,
    odometer_out: i64,
    odometer_in: i64,
    fuel_in: Qty,
}

impl Sample {
    /// A day (1–31) of the month of the samples.
    fn day(&self, day: i64) -> Date {
        kernel::dates::add_days(self.december.first_day(), day - 1)
    }

    fn open_tanks(&self, ctx: &mut WriteCtx<'_>) -> Result<()> {
        for vehicle in [self.car, self.truck] {
            let params = TankCreate {
                org: self.org,
                id: vehicle.id(),
            };
            ctx.call_method(crate::usecases::TANK_CREATE, serde_json::to_value(params)?)?;
        }
        Ok(())
    }

    /// Fuel in the store. A manual operation of the core (Дт 203 Кт 719, a surplus at the book
    /// price) keeps the sample independent of suppliers and of the documents of other modules. 200
    /// × 50,00 = 10 000,00 and 500 × 45,00 = 22 500,00 are the batches that the waybills issue.
    fn stock_the_store(&self, ctx: &mut WriteCtx<'_>, fuels: &Fuels) -> Result<Id> {
        let surplus = module_sdk_ledger::seeding::require_seeded(
            ctx,
            IncomeItem::CODE,
            IncomeItem::SURPLUS.code(),
        )?;
        let e = EntryLine::F;
        let entry = |fuel: Ref<Item>, amount: i64, qty: i64| {
            row(|r| {
                r.write(e.dr, acc::FUEL.account());
                r.write(e.dr_sub1, SubcontoValue::Ref(fuel.id()));
                r.write(e.dr_sub2, SubcontoValue::Ref(self.store.id()));
                r.write(e.cr, acc::OTHER_OPERATING_INCOME_ITEMS.account());
                r.write(e.cr_sub1, SubcontoValue::Ref(surplus));
                r.write(e.amount, Amount::from_int(amount));
                r.write(e.qty, Qty::from_int(qty));
            })
        };
        post(
            ctx,
            ManualOperation::CODE,
            self.org,
            self.day(1),
            "Пальне на складі ПММ (зразок)",
            Row::new(),
            tables(vec![(
                ManualOperationTables::F.entries.name(),
                vec![
                    entry(fuels.petrol, 10000, 200),
                    entry(fuels.diesel, 22500, 500),
                ],
            )]),
        )
    }

    fn norm_order(&self, ctx: &mut WriteCtx<'_>, year: i32) -> Result<Id> {
        let mut header = Row::new();
        NormOrderHeader {
            order_number: Some("12-ПММ".into()),
            basis: Some("Базові норми витрат (доповнення до МР), ред. 1; контрольний замір".into()),
            // blank: the head of the organization approves
            approved_by: None,
        }
        .write(&mut header);

        let car = norm_line(
            self.car,
            PerHundredKm::new(dec!(8.0)),
            "Базові норми витрат, таблиця 1",
        );
        let truck = NormLine {
            transport_norm: Some(PerHundredTkm::new(dec!(1.3))),
            transport_norm_outside: Some(PerHundredTkm::new(dec!(0.9))),
            ..norm_line(
                self.truck,
                PerHundredKm::new(dec!(25.0)),
                "Базові норми витрат, таблиця 3",
            )
        };
        let winter = CoefficientLine {
            date_from: Some(self.day(1)),
            date_to: Date::from_ymd_opt(year + 1, 2, 28),
            comment: Some("−5…−10 °C (Укргідрометцентр)".into()),
            ..coefficient(None, CoefficientCode::Winter, 4)
        };
        let order = norm_order::NormOrderTables {
            norms: vec![car, truck],
            coefficients: vec![
                winter,
                coefficient(Some(self.car), CoefficientCode::City, 10),
                coefficient(Some(self.car), CoefficientCode::Outside, -15),
                coefficient(Some(self.truck), CoefficientCode::Age, 5),
                coefficient(Some(self.truck), CoefficientCode::City, 5),
                coefficient(Some(self.truck), CoefficientCode::Outside, -5),
            ],
        };
        let mut written = Tables::new();
        TableSet::write(&order, &mut written);

        post(
            ctx,
            norm_order::DOC_TYPE,
            self.org,
            self.day(1),
            "",
            header,
            written,
        )
    }

    /// The car: 120 km in the city and 200 km outside; 0,01 × 8 × 120 × 1,14 + 0,01 × 8 × 200 ×
    /// 0,89 = 10,944 + 14,24.
    fn car_waybill(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let journey = Journey {
            time_out: "08:00",
            time_in: "17:30",
            odometer_out: 45000,
            odometer_in: 45320,
            fuel_in: Qty::new(dec!(4.82)),
        };
        let routes = vec![
            route(SegmentKind::City, 120, "По місту"),
            route(SegmentKind::Outside, 200, "Траса до філії і назад"),
        ];
        self.waybill(ctx, self.day(10), self.car, &journey, routes, 30)
    }

    /// The truck, above the norm.
    fn truck_waybill(&self, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        let journey = Journey {
            time_out: "07:00",
            time_in: "19:00",
            odometer_out: 180_000,
            odometer_in: 180_200,
            fuel_in: Qty::from_int(12),
        };
        let routes = vec![
            loaded(route(SegmentKind::City, 40, "Склад — магазин"), 200),
            loaded(
                route(SegmentKind::Outside, 160, "Траса до покупця і назад"),
                800,
            ),
        ];
        self.waybill(ctx, self.day(11), self.truck, &journey, routes, 80)
    }

    /// Posts a waybill of `vehicle`, refuelled once from the store with `refuelled` litres.
    fn waybill(
        &self,
        ctx: &mut WriteCtx<'_>,
        date: Date,
        vehicle: Ref<Vehicle>,
        journey: &Journey,
        routes: Vec<Row>,
        refuelled: i64,
    ) -> Result<Id> {
        let f = WaybillHeader::F;
        let header = row(|h| {
            h.write(f.vehicle, vehicle);
            h.write(f.driver, self.driver);
            h.write(f.time_out, journey.time_out.to_string());
            h.write(f.time_in, journey.time_in.to_string());
            h.write(f.odometer_out, Odometer::from_int(journey.odometer_out));
            h.write(f.odometer_in, Odometer::from_int(journey.odometer_in));
            h.write(f.fuel_in, journey.fuel_in);
            h.write(f.temperature, Celsius::from_int(-7));
        });
        let refuel = row(|r| {
            r.write(RefuelLine::F.source, self.store);
            r.write(RefuelLine::F.qty, Qty::from_int(refuelled));
        });
        let t = waybill::WaybillTables::F;
        post(
            ctx,
            waybill::DOC_TYPE,
            self.org,
            date,
            "",
            header,
            tables(vec![
                (t.routes.name(), routes),
                (t.refuels.name(), vec![refuel]),
            ]),
        )
    }

    /// The act of the month over `waybills`, with a commission of the employees working on its
    /// date.
    fn writeoff_act(&self, ctx: &mut WriteCtx<'_>, waybills: &[Id]) -> Result<Id> {
        let last = self.day(31);
        let mut header = Row::new();
        ActHeader {
            period_from: Some(self.day(1)),
            vehicle: None,
            // blank: the head of the organization approves
            approved_by: None,
        }
        .write(&mut header);

        let lines = waybills
            .iter()
            .map(|w| row(|r| r.write(ActLine::F.waybill, Link::new(*w))))
            .collect();
        let commission = module_sdk_ledger::people::working_commission(
            &ctx.read(),
            &self.org,
            &[],
            None,
            last,
            3,
        )?
        .iter()
        .map(|m| row(|r| m.write(r)))
        .collect();
        post(
            ctx,
            act::DOC_TYPE,
            self.org,
            last,
            "",
            header,
            tables(vec![
                (act::LINES, lines),
                (ActTables::F.commission.name(), commission),
            ]),
        )
    }
}

/// A norm of the order with the base norm alone (l per 100 km).
fn norm_line(vehicle: Ref<Vehicle>, base: PerHundredKm, source: &str) -> NormLine {
    NormLine {
        vehicle,
        base_norm: Some(base),
        transport_norm: None,
        transport_norm_outside: None,
        trailer_mass: None,
        trailer_norm: None,
        equipment_norm: None,
        heater_norm: None,
        norm_source: Some(source.into()),
    }
}

/// A coefficient of the order; without a vehicle it is for all of them.
fn coefficient(
    vehicle: Option<Ref<Vehicle>>,
    code: CoefficientCode,
    percent: i64,
) -> CoefficientLine {
    CoefficientLine {
        vehicle,
        code,
        percent: Percent::from_int(percent),
        date_from: None,
        date_to: None,
        comment: None,
    }
}

/// A segment of a route without cargo.
fn route(kind: SegmentKind, km: i64, description: &str) -> Row {
    let f = RouteLine::F;
    row(|r| {
        r.write(f.kind, kind);
        r.write(f.km, Km::from_int(km));
        r.write(f.description, description.to_string());
    })
}

/// The segment with 5 t of goods on board, `tkm` tonne-kilometres of transport work.
fn loaded(mut route: Row, tkm: i64) -> Row {
    let f = RouteLine::F;
    route.write(f.tkm, Tkm::from_int(tkm));
    route.write(f.cargo, "Товари 5 т".to_string());
    route
}
