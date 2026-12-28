//! Posting of the documents of the module. The amounts are computed by hand: the planned cost of a
//! unit by the quantity, the materials at the cost of the stock (40,00 for a unit in these tests).

use module_sdk_ledger::prelude::*;
use pretty_assertions::assert_eq;

use crate::common::{Plant, a, plant};

type Entry = (String, String, Amount);

fn book(rows: &[(&str, &str, &str)]) -> Vec<Entry> {
    rows.iter()
        .map(|(dr, cr, amount)| (dr.to_string(), cr.to_string(), a(amount)))
        .collect()
}

/// The movements of a document on `register`: the item, the quantity, the resource `resource`.
fn moved(plant: &Plant, doc: Id, register: &str, resource: &str) -> Vec<(Id, Qty, Amount)> {
    plant
        .t
        .read(|ctx| ctx.recorder_movements(&doc))
        .into_iter()
        .filter(|m| m.register == register)
        .map(|m| {
            (
                m.row.dim_id("item").unwrap().unwrap(),
                m.row.qty("qty").unwrap(),
                m.row.amount(resource).unwrap(),
            )
        })
        .collect()
}

/// The opening stock of flour: 100 kg at 40,00.
fn with_flour() -> Plant {
    let mut plant = plant();
    let (raw, flour) = (plant.raw, plant.flour);
    plant.post(
        "opening_balance",
        "2026-10-31",
        json!({}),
        json!({"stock": [{"warehouse": raw, "item": flour, "qty": 100, "amount": "4000",
                          "account": "201"}]}),
    );
    plant
}

/// 4 loaves of bread at the planned 10,00 of materials and 5,00 of wages.
#[test]
fn an_output_is_booked_at_the_planned_cost_by_articles() {
    let mut plant = plant();
    let bread = plant.bread;
    plant.plan(bread, &[("production_materials", "10"), ("salary", "5")]);

    let output = plant.release(&[(bread, 4)]);

    assert_eq!(
        plant.entries(output),
        book(&[("26", "23", "40"), ("26", "23", "20")])
    );
    assert_eq!(
        moved(&plant, output, "stock", "amount"),
        vec![(bread, Qty::from_int(4), a("60"))]
    );
    assert_eq!(
        moved(&plant, output, "production.output", "plannedAmount"),
        vec![(bread, Qty::from_int(4), a("60"))]
    );
}

/// Without a planned cost the quantity is booked at zero until the closing values it; two rows of a
/// product are one batch.
#[test]
fn an_output_without_a_plan_keeps_its_quantity() {
    let mut plant = plant();
    let bread = plant.bread;

    let output = plant.release(&[(bread, 4), (bread, 6)]);

    let entries = plant.t.entries(output);
    let quantities: Vec<_> = entries
        .iter()
        .map(|e| (e.entry.dr_qty, e.entry.amount))
        .collect();
    assert_eq!(
        quantities,
        vec![
            (Some(Qty::from_int(4)), Amount::ZERO),
            (Some(Qty::from_int(6)), Amount::ZERO)
        ]
    );
    assert_eq!(
        moved(&plant, output, "stock", "amount"),
        vec![(bread, Qty::from_int(10), Amount::ZERO)]
    );
}

/// The by-product (6,00) and the returnable waste (5 kg × 2,00) reduce the costs of the main
/// product (НП(С)БО 16 п. 11, 12).
#[test]
fn a_by_product_and_waste_leave_the_costs_of_the_main_product() {
    let mut plant = plant();
    let (shop, finished, bread, bran, crumbs) = (
        plant.shop,
        plant.finished,
        plant.bread,
        plant.loaf,
        plant.flour,
    );

    let output = plant.post(
        "production.output",
        "2026-11-20",
        json!({"division": shop, "warehouse": finished}),
        json!({"products": [{"item": bread, "qty": 4},
                            {"item": bran, "qty": 2, "byProduct": true, "byProductValue": "6"}],
               "waste": [{"item": crumbs, "qty": 5, "price": "2"}]}),
    );

    assert_eq!(
        plant.entries(output),
        book(&[("26", "23", "0"), ("26", "23", "6"), ("201", "23", "10")])
    );
    let org = plant.org;
    assert_eq!(plant.t.net(org, "23", "2026-11-30"), a("-16"));
}

/// 3 kg of flour at 40,00.
#[test]
fn the_materials_are_issued_at_the_cost_of_the_stock() {
    let mut plant = with_flour();
    let (shop, raw, flour, bread) = (plant.shop, plant.raw, plant.flour, plant.bread);

    let issue = plant.post(
        "production.material_issue",
        "2026-11-03",
        json!({"warehouse": raw, "division": shop, "product": bread,
               "expense": {"account": "23"}}),
        json!({"materials": [{"item": flour, "qty": 3}]}),
    );

    assert_eq!(plant.entries(issue), book(&[("23", "201", "120")]));
    let register = plant.t.read(|ctx| ctx.recorder_movements(&issue));
    let issued = register
        .iter()
        .find(|m| m.register == "production.issues")
        .expect("the register of the issues");
    assert_eq!(issued.row.qty("qty").unwrap(), Qty::from_int(3));
    assert_eq!(issued.row.dim_id("product").unwrap(), Some(bread));
}

/// 4 loaves at the planned 15,00 are 60,00 of losses; the culprit returns 20,00 and the supplier
/// 10,00 (Інструкція № 291, рахунок 24).
#[test]
fn a_defect_act_books_the_loss_and_its_recovery() {
    let mut plant = plant();
    let (shop, bread) = (plant.shop, plant.bread);
    plant.plan(bread, &[("production_materials", "10"), ("salary", "5")]);
    let culprit = plant.t.catalog(
        "counterparty",
        "Петренко Іван Степанович",
        json!({"kind": "PERSON"}),
    );
    let supplier = plant.t.counterparty("ТОВ «Млин»");

    let act = plant.post(
        "production.defect_act",
        "2026-11-25",
        json!({"division": shop, "product": bread, "qty": 4, "withinNorm": false,
               "culpablePerson": culprit, "recoveryAmount": "20",
               "supplier": supplier, "claimAmount": "10"}),
        json!({}),
    );

    assert_eq!(
        plant.entries(act),
        book(&[
            ("24", "23", "40"),
            ("24", "23", "20"),
            ("375", "24", "20"),
            ("374", "24", "10"),
        ])
    );
}
