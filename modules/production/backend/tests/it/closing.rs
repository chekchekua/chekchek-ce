//! The closing steps of the production: the defects and the level of a workshop. The amounts are
//! computed by hand from НП(С)БО 16 (п. 11–16) and the methods of the settings of the workshop.

use module_sdk_ledger::prelude::*;
use pretty_assertions::assert_eq;

use crate::common::{Plant, a, book, booked, diagnostics, moved, plant};

const LEVEL: &str = "production.level_1";
const DEFECTS: &str = "production.defects";
const MATERIALS: &str = "production_materials";

/// A count of the work in progress on 30.11.2026: `qty` loaves of bread, completed in full.
fn count(plant: &mut Plant, qty: i64) {
    let (shop, bread) = (plant.shop, plant.bread);
    plant.post(
        "production.wip_count",
        "2026-11-30",
        json!({"division": shop}),
        json!({"items": [{"product": bread, "qty": qty, "completion": 100}]}),
    );
}

/// An act of `qty` defective loaves of bread found in the workshop.
fn defect(plant: &mut Plant, qty: i64, within_norm: bool) -> Id {
    let (shop, bread) = (plant.shop, plant.bread);
    plant.post(
        "production.defect_act",
        "2026-11-25",
        json!({"division": shop, "product": bread, "qty": qty, "withinNorm": within_norm}),
        json!({}),
    )
}

/// The whole chain of the level.
///
/// A: the wages 80,00 without a product follow the materials 300 : 100, that is 60,00 and 20,00.
///
/// B: the variable overhead 40,00 follows the wages, 30,00 and 10,00. The workshop made 80 pieces of
/// the normal 100, so of the fixed 100,00 the products bear 80,00 (60,00 and 20,00) and the cost of
/// sales 20,00 (п. 16).
///
/// C: the output takes all the costs: the bread 300 + 60 + 30 + 60 = 450,00, the loaf 100 + 20 +
/// 10 + 20 = 150,00.
#[test]
fn a_level_allocates_the_costs_and_values_the_output() {
    let mut plant = plant();
    let (bread, loaf) = (plant.bread, plant.loaf);
    plant.set_up(
        json!({"wipMethod": "NONE", "directBase": "DIRECT_MATERIALS",
                        "overheadBase": "DIRECT_WAGES", "capacityMeasure": "OUTPUT_QTY",
                        "normalCapacity": 100}),
    );
    plant.spend(&[
        ("23", MATERIALS, Some(bread), "300"),
        ("23", MATERIALS, Some(loaf), "100"),
        ("23", "salary", None, "80"),
        ("91", "utilities", None, "40"),
        ("91", "depreciation", None, "100"),
    ]);
    let output = plant.release(&[(bread, 60), (loaf, 20)]);

    let level = plant.close(LEVEL);

    assert_eq!(
        booked(&level),
        book(&[
            ("23", "23", "60"),
            ("23", "23", "20"),
            ("23", "91", "30"),
            ("23", "91", "10"),
            ("23", "91", "60"),
            ("23", "91", "20"),
            ("901", "91", "20"),
            ("26", "23", "300"),
            ("26", "23", "60"),
            ("26", "23", "30"),
            ("26", "23", "60"),
            ("26", "23", "100"),
            ("26", "23", "20"),
            ("26", "23", "10"),
            ("26", "23", "20"),
        ])
    );
    // The batches of the output are corrected to the actual cost.
    assert_eq!(
        moved(&level, "stock", "amount"),
        vec![a("150"), a("450")],
        "of the output {output}"
    );
}

/// 50 loaves of bread at the planned 10,00 are 500,00, the actual costs are 420,00: the correction
/// is a red storno of 80,00 (НП(С)БО 9 п. 21).
#[test]
fn an_output_above_its_actual_cost_is_corrected_down() {
    let mut plant = plant();
    let bread = plant.bread;
    plant.set_up(json!({"wipMethod": "NONE"}));
    plant.plan(bread, &[(MATERIALS, "10")]);
    plant.spend(&[("23", MATERIALS, Some(bread), "420")]);
    plant.release(&[(bread, 50)]);

    let level = plant.close(LEVEL);

    assert_eq!(booked(&level), book(&[("26", "23", "-80")]));
    assert_eq!(moved(&level, "stock", "amount"), vec![a("-80")]);
    assert_eq!(moved(&level, "production.calc", "actual"), vec![a("420")]);
}

/// 10 loaves in progress at the planned 10,00 are 100,00 of the costs 540,00; the output costs
/// 440,00, planned 400,00.
#[test]
fn the_counted_work_in_progress_stays_on_23() {
    let mut plant = plant();
    let bread = plant.bread;
    plant.set_up(json!({"wipMethod": "PLANNED_COST"}));
    plant.plan(bread, &[(MATERIALS, "10")]);
    plant.spend(&[("23", MATERIALS, Some(bread), "540")]);
    plant.release(&[(bread, 40)]);
    count(&mut plant, 10);

    let level = plant.close(LEVEL);

    assert_eq!(booked(&level), book(&[("26", "23", "40")]));
    assert_eq!(moved(&level, "production.calc", "wip"), vec![a("100")]);
    assert_eq!(moved(&level, "production.calc", "actual"), vec![a("440")]);
}

#[test]
fn the_costs_of_a_product_without_output_stay_in_progress() {
    let mut plant = plant();
    let bread = plant.bread;
    plant.set_up(json!({"wipMethod": "NONE"}));
    plant.spend(&[("23", MATERIALS, Some(bread), "300")]);

    let level = plant.close(LEVEL);

    assert_eq!(booked(&level), vec![]);
    assert_eq!(moved(&level, "production.calc", "wip"), vec![a("300")]);
    assert_eq!(diagnostics(&level), vec!["production.wip_no_output"]);
}

/// A boiler house spent 100,00 on 4 units of heat: 3 for the administration, 1 for the sales.
#[test]
fn the_services_of_an_auxiliary_shop_go_to_their_consumers() {
    let mut plant = plant();
    let (org, shop) = (plant.org, plant.shop);
    let boiler = plant.t.catalog(
        "division",
        "Котельня",
        json!({"org": org, "kind": "AUXILIARY"}),
    );
    let heat = plant.t.service("Теплова енергія");
    plant.shop = boiler;
    plant.set_up(json!({}));
    plant.spend(&[("23", "fuel_energy", Some(heat), "100")]);
    plant.shop = shop;
    plant.post(
        "production.aux_service_report",
        "2026-11-30",
        json!({"division": boiler, "item": heat}),
        json!({"consumers": [{"qty": 3, "expense": {"account": "92"}},
                             {"qty": 1, "expense": {"account": "93"}}]}),
    );

    let level = plant.close(LEVEL);

    assert_eq!(
        booked(&level),
        book(&[("92", "23", "75"), ("93", "23", "25")])
    );
}

/// 8 good and 2 defective loaves share 100,00, so the defect costs 20,00. Within the norms it comes
/// back into the cost of the output (НП(С)БО 16 п. 11, 14).
#[test]
fn a_defect_within_the_norms_joins_the_cost_of_the_output() {
    let mut plant = plant();
    let bread = plant.bread;
    plant.set_up(json!({"wipMethod": "NONE"}));
    plant.spend(&[("23", MATERIALS, Some(bread), "100")]);
    plant.release(&[(bread, 8)]);
    defect(&mut plant, 2, true);

    let level = plant.close(LEVEL);

    assert_eq!(
        booked(&level),
        book(&[
            ("24", "23", "20"),
            ("23", "24", "20"),
            ("26", "23", "80"),
            ("26", "23", "20"),
        ])
    );
}

/// The same defect above the norms goes to the cost of sales (НП(С)БО 16 п. 11).
#[test]
fn a_defect_above_the_norms_goes_to_the_cost_of_sales() {
    let mut plant = plant();
    let bread = plant.bread;
    plant.set_up(json!({"wipMethod": "NONE"}));
    plant.spend(&[("23", MATERIALS, Some(bread), "100")]);
    plant.release(&[(bread, 8)]);
    defect(&mut plant, 2, false);

    let level = plant.close(LEVEL);

    assert_eq!(
        booked(&level),
        book(&[("24", "23", "20"), ("901", "24", "20"), ("26", "23", "80"),])
    );
}

/// The acts valued at the plan (10,00 a loaf) are written off by their own step: 3 loaves within the
/// norms to the product, 2 above them to the cost of sales.
#[test]
fn the_defects_at_the_planned_cost_are_written_off_by_their_norms() {
    let mut plant = plant();
    let bread = plant.bread;
    plant.set_up(json!({"wipMethod": "NONE"}));
    plant.plan(bread, &[(MATERIALS, "10")]);
    defect(&mut plant, 3, true);
    defect(&mut plant, 2, false);

    let step = plant.close(DEFECTS);

    assert_eq!(
        booked(&step),
        book(&[("23", "24", "30"), ("901", "24", "20")])
    );
}
