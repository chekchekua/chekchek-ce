//! Posting of the documents that move the goods of a store, of the sales through a delivery service
//! and a payment agent, and the write-off of the markup at the closing. The amounts are computed by
//! hand: the markup of a disposal is its sale value by the average percentage (П(С)БО 9 п. 22), the
//! VAT in a price is 20/120.
//!
//! The store opens with 10 kettles at 90,00 that cost 600,00: the percentage is 300 / 900 = 1/3.

use module_sdk_ledger::prelude::*;
use pretty_assertions::assert_eq;

use crate::common::{Shop, a, book, shop};

fn shop_with_kettles() -> Shop {
    let mut shop = shop();
    let kettle = shop.kettle;
    shop.open(&[(kettle, 10, "90", "600")]);
    shop
}

/// A warehouse at cost with 10 kettles at 40,00, the cost the stand-in of the costing gives.
fn wholesale(shop: &mut Shop) -> Id {
    let (org, kettle) = (shop.org, shop.kettle);
    let warehouse = shop.t.warehouse("Оптовий склад");
    shop.t.post_doc(
        "opening_balance",
        org,
        "2026-10-31",
        json!({}),
        json!({"stock": [{"warehouse": warehouse, "item": kettle, "qty": 10, "amount": "400"}]}),
    );
    warehouse
}

fn sorted(mut entries: Vec<(String, String, Amount)>) -> Vec<(String, String, Amount)> {
    entries.sort();
    entries
}

#[test]
fn the_opening_puts_the_goods_at_sale_value_with_their_markup() {
    let mut shop = shop();
    let kettle = shop.kettle;

    let opening = shop.open(&[(kettle, 10, "90", "600")]);

    assert_eq!(
        shop.entries(opening),
        book(&[("282", "00", "900"), ("00", "285", "300")])
    );
}

/// 5 kettles that cost 200,00 come at 90,00: the markup is 450 − 200.
#[test]
fn a_transfer_into_the_store_brings_the_cost_and_the_markup() {
    let mut shop = shop();
    let kettle = shop.kettle;
    let from = wholesale(&mut shop);

    let transfer = shop.post(
        "retail.transfer_in",
        "2026-11-03",
        json!({"warehouseFrom": from}),
        json!({"goods": [{"item": kettle, "qty": 5, "price": "90"}]}),
    );

    assert_eq!(
        sorted(shop.entries(transfer)),
        book(&[("282", "281", "200"), ("282", "285", "250")])
    );
    assert_eq!(
        shop.moved(transfer, "retail.stock", &["sale"]),
        vec![("retail.stock".into(), 1, Some(kettle), vec![a("450")])]
    );
}

/// 3 kettles at 90,00 are 270,00: the markup 90,00, the cost 180,00.
#[test]
fn a_transfer_out_of_the_store_takes_its_markup_away() {
    let mut shop = shop_with_kettles();
    let kettle = shop.kettle;
    let to = shop.t.warehouse("Оптовий склад");

    let transfer = shop.post(
        "retail.transfer_out",
        "2026-11-05",
        json!({"target": "WAREHOUSE", "warehouseTo": to}),
        json!({"goods": [{"item": kettle, "qty": 3}]}),
    );

    assert_eq!(
        shop.entries(transfer),
        book(&[("281", "282", "180"), ("285", "282", "90")])
    );
    assert_eq!(
        shop.moved(transfer, "stock", &["amount"]),
        vec![("stock".into(), 1, Some(kettle), vec![a("180")])]
    );
}

/// A shortage of 2 kettles (180,00: the markup 60,00, the cost 120,00) without a culprit stays off
/// the balance (П(С)БО 9 п. 27) and bears the VAT of п. 198.5 ПКУ on the cost: 24,00.
#[test]
fn a_shortage_is_written_off_at_cost_with_its_vat() {
    let mut shop = shop_with_kettles();
    let kettle = shop.kettle;

    let writeoff = shop.post(
        "retail.writeoff",
        "2026-11-20",
        json!({"reason": "SHORTAGE"}),
        json!({"goods": [{"item": kettle, "qty": 2, "kind": "UNKNOWN"}]}),
    );

    assert_eq!(
        shop.entries(writeoff),
        book(&[
            ("947", "282", "120"),
            ("285", "282", "60"),
            ("072", "", "120"),
            ("947", "641", "24"),
        ])
    );
    assert_eq!(
        shop.moved(writeoff, "vat_events", &["amountWithVat", "vatAmount"]),
        vec![("vat_events".into(), 1, None, vec![a("144"), a("24")])]
    );
}

/// A surplus kettle comes at 90,00: the markup 30,00, the income 60,00.
#[test]
fn a_surplus_is_an_income_at_cost() {
    let mut shop = shop_with_kettles();
    let kettle = shop.kettle;

    let surplus = shop.post(
        "retail.surplus",
        "2026-11-20",
        json!({}),
        json!({"goods": [{"item": kettle, "qty": 1}]}),
    );

    assert_eq!(
        shop.entries(surplus),
        book(&[("282", "719", "60"), ("282", "285", "30")])
    );
}

/// Of the markup 300,00 the goods sold bear 300 × 270 / 900 = 90,00.
#[test]
fn the_closing_writes_off_the_markup_of_the_goods_sold() {
    let mut shop = shop_with_kettles();
    let kettle = shop.kettle;
    shop.z(
        "2026-11-10",
        "1",
        json!({"salesCash": "270"}),
        json!({"goods": [{"item": kettle, "qty": 3, "amount": "270"}]}),
    );

    let org = shop.org;
    let outcome = shop.t.write(|ctx| {
        let step = ctx
            .app()
            .closing_steps()
            .iter()
            .find(|s| s.code() == "retail.markup")
            .cloned()
            .expect("the step of the module");
        module_sdk_ledger::testing::run_closing_step(
            ctx,
            step.as_ref(),
            &org,
            "2026-11".parse().unwrap(),
        )
    });

    let entries: Vec<(String, String, Amount)> = outcome
        .movements
        .gl
        .iter()
        .map(|e| (e.dr.to_string(), e.cr.to_string(), e.amount))
        .collect();
    assert_eq!(
        entries,
        book(&[("285", "282", "90"), ("902", "282", "-90")])
    );
}

/// The parties of a sale through the internet: the retail buyer with its contract, an agent (a
/// delivery or a payment service) with its own.
struct Internet {
    buyer: Id,
    sale: Id,
    agent: Id,
    service: Id,
}

fn internet(shop: &mut Shop) -> Internet {
    let org = shop.org;
    let buyer = shop.t.by_code("counterparty", "retail_nonpayer");
    let sale = shop
        .t
        .contract(org, module_sdk_ledger::typed::Ref::new(buyer), "SALE");
    let agent = shop.t.counterparty("ТОВ «Швидка Доставка»");
    let service = shop
        .t
        .contract(org, module_sdk_ledger::typed::Ref::new(agent), "OTHER");
    Internet {
        buyer,
        sale,
        agent,
        service,
    }
}

/// 2 kettles for 180,00 (VAT 30,00) that cost 80,00 go to the delivery service: the shipment is the
/// first event. The service delivers them and collects the money.
#[test]
fn a_delivery_ships_at_the_handover_and_sells_at_the_report() {
    let mut shop = shop();
    let (org, kettle) = (shop.org, shop.kettle);
    let from = wholesale(&mut shop);
    let transit = shop.t.warehouse("Товари у службі доставки");
    let parties = internet(&mut shop);

    let handover = shop.t.post_doc(
        "retail.delivery_handover",
        org,
        "2026-11-16",
        json!({"counterparty": parties.buyer, "contract": parties.sale,
               "deliveryService": parties.agent, "deliveryServiceContract": parties.service,
               "warehouse": from, "deliveryWarehouse": transit,
               "trackingNumber": "20450000000001"}),
        json!({"goods": [{"item": kettle, "qty": 2, "price": "90"}]}),
    );
    assert_eq!(
        sorted(shop.entries(handover)),
        book(&[("281", "281", "80"), ("643", "641", "30")])
    );

    let report = shop.t.post_doc(
        "retail.delivery_report",
        org,
        "2026-11-18",
        json!({"deliveryService": parties.agent, "deliveryServiceContract": parties.service}),
        json!({"parcels": [{"handover": handover, "collected": "180"}]}),
    );
    assert_eq!(
        sorted(shop.entries(report)),
        book(&[
            ("361", "702", "180"),
            ("377", "361", "180"),
            ("702", "643", "30"),
            ("902", "281", "80"),
        ])
    );
}

/// The buyer pays the agent 180,00: an advance, the money is held by the agent. The transfer of
/// 171,00 less the fee of 9,00 is the first event on the whole price: the VAT 30,00.
#[test]
fn a_payment_agent_holds_the_advance_until_it_transfers_it() {
    let mut shop = shop();
    let org = shop.org;
    let parties = internet(&mut shop);
    let bank = shop
        .t
        .bank_account(org, "Поточний рахунок", "UAH", json!({}));
    let payments = json!({"buyerPayments": [{"counterparty": parties.buyer,
                                             "contract": parties.sale,
                                             "order": "1001", "amount": "180"}]});

    let held = shop.t.post_doc(
        "retail.agent_payment",
        org,
        "2026-11-14",
        json!({"agent": parties.agent, "agentContract": parties.service}),
        payments.clone(),
    );
    assert_eq!(shop.entries(held), book(&[("377", "681", "180")]));

    let settled = shop.t.post_doc(
        "retail.agent_settlement",
        org,
        "2026-11-16",
        json!({"agent": parties.agent, "agentContract": parties.service,
               "bankAccount": bank, "withheldFee": "9"}),
        payments,
    );
    assert_eq!(
        shop.entries(settled),
        book(&[
            ("311", "377", "171"),
            ("93", "377", "9"),
            ("643", "641", "30"),
        ])
    );
}
