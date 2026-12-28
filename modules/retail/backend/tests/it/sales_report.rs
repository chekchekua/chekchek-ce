//! Posting of «Звіт про роздрібні продажі» (Z-звіт). The amounts are computed by hand from the
//! norms: the VAT in a price is 20/120 (ПКУ п. 194.1, 188.1), the goods of a store at sale prices
//! leave at their accounting price (П(С)БО 9 п. 22), the cash is rounded by Постанова НБУ № 25.
//!
//! The store opens with 10 kettles at 90,00 that cost 600,00, so their markup is 300,00.

use module_sdk_ledger::prelude::*;
use pretty_assertions::assert_eq;

use crate::common::{Shop, a, book, shop, shop_at_cost, shop_without_vat};

const SOLD_ON: &str = "2026-11-10";
const RETURNED_ON: &str = "2026-11-15";

fn open_with_kettles(mut shop: Shop) -> Shop {
    let kettle = shop.kettle;
    shop.open(&[(kettle, 10, "90", "600")]);
    shop
}

/// 3 kettles for 270,00 in cash on [`SOLD_ON`].
fn sell_three_kettles(shop: &mut Shop) -> Id {
    let kettle = shop.kettle;
    shop.z(
        SOLD_ON,
        "1",
        json!({"salesCash": "270"}),
        json!({"goods": [{"item": kettle, "qty": 3, "amount": "270"}]}),
    )
}

/// 1 kettle of [`sell_three_kettles`] comes back for 90,00 in cash on [`RETURNED_ON`].
fn return_a_kettle(shop: &mut Shop, sale_date: &str) -> Id {
    let kettle = shop.kettle;
    shop.z(
        RETURNED_ON,
        "2",
        json!({"returnsCash": "90"}),
        json!({"returns": [{"item": kettle, "qty": 1, "amount": "90",
                            "saleDate": sale_date, "paymentForm": "CASH"}]}),
    )
}

#[track_caller]
fn set_price(shop: &mut Shop, price: &str) -> Id {
    let kettle = shop.kettle;
    shop.post(
        "retail.price_setting",
        "2026-11-12",
        json!({}),
        json!({"goods": [{"item": kettle, "newPrice": price}]}),
    )
}

/// The weights of the rows are 270 : 60 = 9 : 2, so the cash 165,00 is 135,00 + 30,00, the card
/// 110,00 is 90,00 + 20,00, the other form 55,00 is 45,00 + 10,00, and the VAT 330 / 6 = 55,00 is
/// 45,00 + 10,00.
#[test]
fn the_revenue_is_shared_by_the_forms_of_payment() {
    let mut shop = shop();
    let (kettle, cup) = (shop.kettle, shop.cup);
    shop.open(&[(kettle, 10, "90", "600"), (cup, 10, "60", "400")]);
    let agent = shop
        .t
        .catalog("counterparty", "Служба доставки", json!({"kind": "LEGAL"}));
    let contract = shop.t.catalog(
        "contract",
        "Договір про доставку",
        json!({"counterparty": agent, "org": shop.org, "kind": "OTHER"}),
    );

    let z = shop.z(
        SOLD_ON,
        "1",
        json!({"salesCash": "165", "salesCard": "110", "salesOther": "55",
               "agent": agent, "agentContract": contract}),
        json!({"goods": [{"item": kettle, "qty": 3, "amount": "270"},
                         {"item": cup, "qty": 1, "amount": "60"}]}),
    );

    assert_eq!(
        shop.entries(z),
        book(&[
            ("308", "702", "135"),
            ("333", "702", "90"),
            ("377", "702", "45"),
            ("702", "641", "45"),
            ("902", "282", "270"),
            ("308", "702", "30"),
            ("333", "702", "20"),
            ("377", "702", "10"),
            ("702", "641", "10"),
            ("902", "282", "60"),
            ("301", "308", "165"),
        ])
    );
    assert_eq!(
        shop.moved(z, "retail.sales", &["gross", "vat", "sale"]),
        vec![
            (
                "retail.sales".into(),
                1,
                Some(kettle),
                vec![a("270"), a("45"), a("270")]
            ),
            (
                "retail.sales".into(),
                1,
                Some(cup),
                vec![a("60"), a("10"), a("60")]
            ),
        ]
    );
    assert_eq!(
        shop.moved(z, "retail.stock", &["sale"]),
        vec![
            ("retail.stock".into(), -1, Some(kettle), vec![a("270")]),
            ("retail.stock".into(), -1, Some(cup), vec![a("60")]),
        ]
    );
    // The first event of the retail buyer: the shipment and the payment (ПКУ п. 187.1).
    assert_eq!(
        shop.moved(z, "vat_events", &["amountWithVat", "vatAmount"]),
        vec![
            ("vat_events".into(), 1, None, vec![a("330"), a("55")]),
            ("vat_events".into(), 1, None, vec![a("330"), a("0")]),
        ]
    );
}

/// The day's VAT is that of its net total: 330 − 60 = 270, 270 / 6 = 45,00, so the return takes
/// 55 − 45 = 10,00 back.
#[test]
fn a_return_of_the_same_day_is_a_storno_of_the_sale() {
    let mut shop = shop();
    let (kettle, cup) = (shop.kettle, shop.cup);
    shop.open(&[(kettle, 10, "90", "600"), (cup, 10, "60", "400")]);

    let z = shop.z(
        SOLD_ON,
        "1",
        json!({"salesCash": "330", "returnsCash": "60"}),
        json!({"goods": [{"item": kettle, "qty": 3, "amount": "270"},
                         {"item": cup, "qty": 1, "amount": "60"}],
               "returns": [{"item": cup, "qty": 1, "amount": "60",
                            "saleDate": SOLD_ON, "paymentForm": "CASH"}]}),
    );

    assert_eq!(
        shop.entries(z),
        book(&[
            ("308", "702", "270"),
            ("702", "641", "45"),
            ("902", "282", "270"),
            ("308", "702", "60"),
            ("702", "641", "10"),
            ("902", "282", "60"),
            ("308", "702", "-60"),
            ("702", "641", "-10"),
            ("902", "282", "-60"),
            ("301", "308", "270"),
        ])
    );
    let org = shop.org;
    assert_eq!(shop.t.net(org, "301", SOLD_ON), a("270"));
    assert_eq!(shop.t.net(org, "641", SOLD_ON), a("-45"));
}

/// The kettle comes back at the 90,00 it left at, and the 10,00 up to the new price is a markup.
#[test]
fn a_return_after_a_price_rise_is_revalued_up() {
    let mut shop = open_with_kettles(shop());
    sell_three_kettles(&mut shop);
    // 7 kettles × (100 − 90)
    let price = set_price(&mut shop, "100");
    assert_eq!(shop.entries(price), book(&[("282", "285", "70")]));

    let z = return_a_kettle(&mut shop, SOLD_ON);

    assert_eq!(
        shop.entries(z),
        book(&[
            ("704", "308", "90"),
            ("643", "704", "15"),
            ("282", "902", "90"),
            ("282", "285", "10"),
            ("308", "301", "90"),
        ])
    );
    assert_eq!(
        shop.moved(z, "retail.sales", &["gross", "vat", "sale"]),
        vec![(
            "retail.sales".into(),
            -1,
            Some(shop.kettle),
            vec![a("90"), a("15"), a("90")]
        )]
    );
}

/// The price falls below the cost. For the goods on hand the average percentage is 300 / (630 +
/// 270) = 1/3, so of the markdown 7 × 70 = 490,00 the markup bears 630 / 3 = 210,00 and the
/// expenses 280,00 (П(С)БО 9 п. 25).
///
/// Before the return the percentage is (300 − 210) / (140 + 270) = 0,219512…, the markup in 90,00
/// is 19,76, the rest of the markdown 70,00 − 19,76 = 50,24 is an expense.
#[test]
fn a_return_after_a_markdown_below_cost_is_written_down() {
    let mut shop = open_with_kettles(shop());
    sell_three_kettles(&mut shop);
    let price = set_price(&mut shop, "20");
    assert_eq!(
        shop.entries(price),
        book(&[("285", "282", "210"), ("946", "282", "280")])
    );

    let z = return_a_kettle(&mut shop, SOLD_ON);

    assert_eq!(
        shop.entries(z),
        book(&[
            ("704", "308", "90"),
            ("643", "704", "15"),
            ("282", "902", "90"),
            ("285", "282", "19.76"),
            ("946", "282", "50.24"),
            ("308", "301", "90"),
        ])
    );
}

/// 1095 days after the tax invoice the adjustment cannot be registered (ПКУ п. 192.1), so the VAT
/// of the return is an expense and no event of VAT is recorded.
#[test]
fn the_vat_of_a_return_past_the_term_of_the_adjustment_is_an_expense() {
    let mut shop = open_with_kettles(shop());
    // The desk has the money to pay out.
    sell_three_kettles(&mut shop);

    let z = return_a_kettle(&mut shop, "2019-06-03");

    assert_eq!(
        shop.entries(z),
        book(&[
            ("704", "308", "90"),
            ("643", "704", "15"),
            ("949", "643", "15"),
            ("282", "902", "90"),
            ("308", "301", "90"),
        ])
    );
    assert_eq!(shop.moved(z, "vat_events", &["vatAmount"]), vec![]);
}

/// The rounding is no discount (Постанова НБУ № 25 п. 4): the revenue and its VAT are those of the
/// check, the difference is another expense or income.
#[test]
fn the_rounding_of_the_cash_does_not_change_the_revenue() {
    let mut shop = open_with_kettles(shop());
    let kettle = shop.kettle;

    // 90,02 / 6 = 15,00
    let down = shop.z(
        SOLD_ON,
        "1",
        json!({"salesCash": "90.00", "salesRounding": "-0.02"}),
        json!({"goods": [{"item": kettle, "qty": 1, "amount": "90.02"}]}),
    );
    assert_eq!(
        shop.entries(down),
        book(&[
            ("308", "702", "90"),
            ("949", "702", "0.02"),
            ("702", "641", "15"),
            ("902", "282", "90"),
            ("301", "308", "90"),
        ])
    );

    // 90,08 / 6 = 15,01
    let up = shop.z(
        "2026-11-11",
        "2",
        json!({"salesCash": "90.10", "salesRounding": "0.02"}),
        json!({"goods": [{"item": kettle, "qty": 1, "amount": "90.08"}]}),
    );
    assert_eq!(
        shop.entries(up),
        book(&[
            ("308", "702", "90.08"),
            ("702", "641", "15.01"),
            ("902", "282", "90"),
            ("308", "719", "0.02"),
            ("301", "308", "90.10"),
        ])
    );
}

#[test]
fn without_vat_the_report_books_the_whole_revenue() {
    let mut shop = open_with_kettles(shop_without_vat());

    let z = sell_three_kettles(&mut shop);

    assert_eq!(
        shop.entries(z),
        book(&[
            ("308", "702", "270"),
            ("902", "282", "270"),
            ("301", "308", "270"),
        ])
    );
    assert_eq!(shop.moved(z, "vat_events", &["vatAmount"]), vec![]);
    assert_eq!(
        shop.moved(z, "retail.sales", &["gross", "vat"]),
        vec![(
            "retail.sales".into(),
            1,
            Some(shop.kettle),
            vec![a("270"), a("0")]
        )]
    );
}

/// A store at cost asks the costing for the cost of the goods sold (40,00 for a unit); a returned
/// kettle comes back at the cost it left at (П(С)БО 9 п. 16).
#[test]
fn a_store_at_cost_writes_the_goods_off_by_the_costing() {
    let mut shop = shop_at_cost();
    let (org, warehouse, kettle) = (shop.org, shop.warehouse, shop.kettle);
    shop.t.post_doc(
        "opening_balance",
        org,
        "2026-10-31",
        json!({}),
        json!({"stock": [{"warehouse": warehouse, "item": kettle, "qty": 10, "amount": "500"}]}),
    );

    let sale = sell_three_kettles(&mut shop);
    let mut booked = shop.entries(sale);
    booked.sort();
    assert_eq!(
        booked,
        book(&[
            ("301", "308", "270"),
            ("308", "702", "270"),
            ("702", "641", "45"),
            ("902", "281", "120"),
        ])
    );

    let back = return_a_kettle(&mut shop, SOLD_ON);
    assert_eq!(
        shop.entries(back),
        book(&[
            ("704", "308", "90"),
            ("643", "704", "15"),
            ("281", "902", "40"),
            ("308", "301", "90"),
        ])
    );
    assert_eq!(
        shop.moved(back, "stock", &["amount"]),
        vec![("stock".into(), 1, Some(kettle), vec![a("40")])]
    );
}

/// A shift that crosses midnight books the checks of each day on that day (ПКУ п. 187.1 «б»).
#[test]
fn a_night_shift_is_booked_by_the_days_of_its_checks() {
    let mut shop = shop();
    let (kettle, cup) = (shop.kettle, shop.cup);
    shop.open(&[(kettle, 10, "90", "600"), (cup, 10, "60", "400")]);

    let z = shop.z(
        "2026-11-11",
        "1",
        json!({"salesCash": "150"}),
        json!({"goods": [{"item": kettle, "qty": 1, "amount": "90", "checkDate": "2026-11-10"},
                         {"item": cup, "qty": 1, "amount": "60", "checkDate": "2026-11-11"}],
               "checkDays": [{"date": "2026-11-10", "salesCash": "90"},
                             {"date": "2026-11-11", "salesCash": "60"}]}),
    );

    let by_day: Vec<(String, String, Amount)> = shop
        .t
        .entries(z)
        .into_iter()
        .map(|e| {
            (
                e.moment.date.to_string(),
                e.entry.dr.to_string(),
                e.entry.amount,
            )
        })
        .collect();
    assert_eq!(
        by_day,
        [
            ("2026-11-10", "308", "90"),
            ("2026-11-10", "702", "15"),
            ("2026-11-10", "902", "90"),
            ("2026-11-10", "301", "90"),
            ("2026-11-11", "308", "60"),
            ("2026-11-11", "702", "10"),
            ("2026-11-11", "902", "60"),
            ("2026-11-11", "301", "60"),
        ]
        .map(|(day, dr, amount)| (day.to_string(), dr.to_string(), a(amount)))
    );
    let org = shop.org;
    assert_eq!(shop.t.net(org, "301", "2026-11-10"), a("90"));
    assert_eq!(shop.t.net(org, "301", "2026-11-11"), a("150"));
}
