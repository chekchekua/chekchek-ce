//! `trade.customer_return` and `trade.supplier_return`.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::amount as a;
use pretty_assertions::assert_eq;

use super::support::{World, sheet, world};

/// A sale of 5 × 120,00 = 600,00.
fn sold(w: &mut World) -> Id {
    w.with_buyer(
        "trade.sales_invoice",
        "2026-03-05",
        json!({}),
        json!({"goods": [{"item": w.sugar, "qty": 5, "price": 120}]}),
    )
}

/// The buyer returns 2 × 120,00 = 240,00 of an unpaid sale, their cost entered as 90,00.
fn returned(w: &mut World) -> Id {
    w.with_buyer(
        "trade.customer_return",
        "2026-03-10",
        json!({}),
        json!({"goods": [{"item": w.sugar, "qty": 2, "price": 120, "cost": 90}]}),
    )
}

/// The revenue goes down through 704 by 240,00 (НП(С)БО 15; Інструкція № 291), its VAT of 40,00
/// waits on 643 for the registered adjustment (п. 192.1 ПКУ), and the goods come back at their
/// cost of 90,00. The buyer owes 600 − 240 = 360,00, so no advance arises.
#[test]
fn a_return_of_unpaid_goods_lowers_the_debt() {
    let mut w = world();
    sold(&mut w);
    let doc = returned(&mut w);

    assert_eq!(
        w.entries(doc),
        sheet(&[
            ("704", "361", "240.00"),
            ("643", "704", "40.00"),
            ("281", "902", "90.00"),
        ])
    );
    assert_eq!(
        w.movements(doc, "stock", &["amount"]),
        [(1, vec![a("90.00")])]
    );
    assert_eq!(
        w.movements(doc, "settlements", &["amount", "vatAmount"]),
        [(-1, vec![a("240.00"), a("40.00")])]
    );
    assert_eq!(w.t.net(w.org, "361", "2026-03-10"), a("360.00"));
}

/// After the sale was paid in full there is no debt to lower: the 240,00 returned are the buyer's
/// money, an advance on 681 (Дт 361 Кт 681).
#[test]
fn a_return_of_paid_goods_becomes_an_advance() {
    let mut w = world();
    sold(&mut w);
    let payment = w.paid_by_buyer("2026-03-06", "600");
    assert_eq!(w.entries(payment), sheet(&[("311", "361", "600.00")]));
    let doc = returned(&mut w);

    assert_eq!(
        w.entries(doc),
        sheet(&[
            ("704", "361", "240.00"),
            ("643", "704", "40.00"),
            ("281", "902", "90.00"),
            ("361", "681", "240.00"),
        ])
    );
    assert_eq!(w.t.net(w.org, "361", "2026-03-10"), Amount::ZERO);
    assert_eq!(w.t.net(w.org, "681", "2026-03-10"), a("-240.00"));
}

/// 10 × 72,00 = 720,00 were bought; 2 × 72,00 = 144,00 go back. The tax credit falls by
/// 144 × 20 / 120 = 24,00 (Дт 631 Кт 644, п. 192.1 ПКУ), the goods leave the batch by a costing
/// request (Дт 631 Кт 281), and the debt to the supplier is 720 − 144 = 576,00.
#[test]
fn a_return_to_the_supplier_lowers_the_debt_and_the_tax_credit() {
    let mut w = world();
    let receipt = w.with_supplier(
        "trade.purchase_receipt",
        "2026-03-02",
        json!({}),
        json!({"goods": [{"item": w.sugar, "qty": 10, "price": 72}]}),
    );
    let doc = w.with_supplier(
        "trade.supplier_return",
        "2026-03-12",
        json!({"receipt": receipt}),
        json!({"goods": [{"item": w.sugar, "qty": 2, "price": 72}]}),
    );

    assert_eq!(w.entries(doc), sheet(&[("631", "644", "24.00")]));
    assert_eq!(
        w.movements(doc, "settlements", &["amount", "vatAmount"]),
        [(-1, vec![a("144.00"), a("24.00")])]
    );
    let two = "2".parse().unwrap();
    assert_eq!(w.issues(doc), [(w.sugar, two, "631".into(), "281".into())]);
}
