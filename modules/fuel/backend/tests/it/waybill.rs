//! What «Подорожній лист» posts: the refuels into the tank, the consumption within the norm to the
//! cost address of the vehicle and the consumption above it to 949, and the turnover of the
//! registers. The requests of cost are read before the costing module values them.
//!
//! The norm is that of a car (formula (3) of the МР, п. 4.1) with 8,0 l per 100 km, +10 % in a
//! city (п. 3.1.4) and −15 % outside (п. 3.2.1). The trip of the tests is 100 km in the city and
//! 200 km outside: 0,01 × 8 × 100 × 1,10 + 0,01 × 8 × 200 × 0,85 = 8,80 + 13,60 = 22,40 l. The tank
//! is empty at the start and takes 40 l.

use mod_fuel::FuelModule;
use mod_fuel::registers::VehicleFuelRecord;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::CostingProvider;
use module_sdk_ledger::testing::TestApp;
use pretty_assertions::assert_eq;

use crate::rules::{NoCosting, NoCostingCalc};

const WAYBILL: &str = "fuel.waybill";

fn app() -> TestApp {
    TestApp::builder()
        .configure(|m| {
            m.contribute::<dyn CostingProvider>(NoCosting);
            m.calculator(NoCostingCalc);
        })
        .module(FuelModule)
        .build()
}

/// Saves the draft of the trip, with the fuel left on return.
fn trip(t: &mut TestApp, fuel_in: Option<&str>) -> Id {
    let org = t.org("ТОВ «Перевізник»");
    t.set_policy(org, "2026-01-01", &AccountingPolicy::default());
    let litre = t.unit("l");
    let petrol = t.catalog(
        "item",
        "Бензин А-95",
        json!({"kind": "MATERIAL", "unit": litre, "stockAccount": "203", "vatRate": "20", "uktzed": "2710"}),
    );
    let store = t.catalog(
        "warehouse",
        "Склад ПММ",
        json!({"kind": "WHOLESALE", "fuelPlace": "STORE"}),
    );
    let driver = t.employee(org, "Водій Тест", json!({}));
    let car = t.catalog(
        "vehicle",
        "Легковий",
        json!({"org": org, "regNumber": "АА 0001 ВВ", "vehicleType": "CAR", "fuelType": "PETROL",
               "fuelAccounting": true, "fuelItem": petrol, "tankCapacity": "50",
               "expense": {"account": "92"}}),
    );
    t.ok("fuel.tank.create", json!({"org": org, "id": car}));
    t.post_doc(
        "fuel.norm_order",
        org,
        "2026-04-01",
        json!({"orderNumber": "1", "basis": "Базові норми витрат"}),
        json!({
            "norms": [{"vehicle": car, "baseNorm": "8"}],
            "coefficients": [
                {"vehicle": car, "code": "CITY", "percent": "10"},
                {"vehicle": car, "code": "OUTSIDE", "percent": "-15"}
            ]
        }),
    );
    let doc = t.doc_json(
        WAYBILL,
        org,
        "2026-04-10",
        json!({"vehicle": car, "driver": driver, "odometerOut": "1000", "odometerIn": "1300",
               "fuelIn": fuel_in}),
        json!({
            "routes": [{"kind": "CITY", "km": "100"}, {"kind": "OUTSIDE", "km": "200"}],
            "refuels": [{"source": store, "qty": "40"}]
        }),
    );
    let saved = t.save_doc(doc, false);
    Id::parse(saved["id"].as_str().unwrap()).unwrap()
}

/// What the waybill posts.
fn posting(t: &TestApp, waybill: Id) -> Result<MovementSet> {
    let doc = t.doc(waybill);
    t.read(|ctx| {
        let ty = ctx.app().document_type(WAYBILL)?;
        Ok(PostingCtx::new(*ctx, &doc).build(ty))
    })
}

/// The debit account and the litres of each request.
fn requests(set: &MovementSet) -> Vec<(&str, &str, String)> {
    set.costing
        .iter()
        .map(|r| {
            (
                r.dr_account.as_str(),
                r.cr_account.as_str(),
                module_sdk_ledger::kernel::format_qty_ua(r.qty),
            )
        })
        .collect()
}

fn turnover(set: &MovementSet) -> [String; 4] {
    let f = VehicleFuelRecord::F;
    let m = set
        .regs
        .iter()
        .find(|m| m.register == VehicleFuelRecord::CODE)
        .expect("the turnover of the fuel");
    [f.norm_qty, f.actual_qty, f.over_norm_qty, f.economy_qty].map(|q| {
        let (_, value) = m.values.iter().find(|(name, _)| name == q.name()).unwrap();
        match value {
            module_sdk_ledger::ResValue::Qty(litres) => {
                module_sdk_ledger::kernel::format_qty_ua(*litres)
            }
            other => panic!("{other:?}"),
        }
    })
}

/// 10 l are left: 40 − 10 = 30,00 l are burnt, 30,00 − 22,40 = 7,60 l above the norm.
#[test]
fn the_fuel_above_the_norm_goes_to_949() {
    let mut t = app();
    let waybill = trip(&mut t, Some("10"));

    let set = posting(&t, waybill).unwrap();

    assert_eq!(
        requests(&set),
        [
            ("203", "203", "40".to_string()),
            ("92", "203", "22,4".to_string()),
            ("949", "203", "7,6".to_string()),
        ]
    );
    assert_eq!(turnover(&set), ["22,4", "30", "7,6", "0"]);
}

/// 20 l are left: 20,00 l are burnt, all within the norm; 22,40 − 20,00 = 2,40 l are saved.
#[test]
fn a_saving_writes_off_the_fuel_burnt() {
    let mut t = app();
    let waybill = trip(&mut t, Some("20"));

    let set = posting(&t, waybill).unwrap();

    assert_eq!(
        requests(&set),
        [
            ("203", "203", "40".to_string()),
            ("92", "203", "20".to_string()),
        ]
    );
    assert_eq!(turnover(&set), ["22,4", "20", "0", "2,4"]);
}

/// Without the fuel left the litres burnt are unknown: the posting is refused, and no trip is
/// recorded with zero litres.
#[test]
fn an_unknown_consumption_is_not_posted_as_zero() {
    let mut t = app();
    let waybill = trip(&mut t, None);

    let err = posting(&t, waybill).unwrap_err();

    assert!(err.to_string().contains("Залишок при поверненні"), "{err}");
}
