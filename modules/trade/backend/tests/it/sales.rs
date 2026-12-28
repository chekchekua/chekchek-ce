//! `trade.sales_invoice`: revenue, VAT by the first event and the offset of an advance.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::amount as a;
use pretty_assertions::assert_eq;

use super::support::{sheet, world, world_without_vat};

/// 5 × 120,00 with VAT = 600,00: revenue on 702, VAT 600 × 20 / 120 = 100,00 on the shipment as
/// the first event (п. 187.1 «б» ПКУ). The goods leave by a costing request: 5 units, Дт 902
/// Кт 281 (Інструкція № 291).
#[test]
fn a_shipment_without_an_advance_is_the_first_event() {
    let mut w = world();
    let doc = w.with_buyer(
        "trade.sales_invoice",
        "2026-03-05",
        json!({}),
        json!({"goods": [{"item": w.sugar, "qty": 5, "price": 120}]}),
    );

    assert_eq!(
        w.entries(doc),
        sheet(&[("361", "702", "600.00"), ("702", "641", "100.00")])
    );
    assert_eq!(
        w.movements(doc, "settlements", &["amount", "vatAmount"]),
        [(1, vec![a("600.00"), a("100.00")])]
    );
    assert_eq!(
        w.movements(doc, "vat_events", &["amountWithVat", "vatAmount"]),
        [(1, vec![a("600.00"), a("100.00")])]
    );

    let five = "5".parse().unwrap();
    assert_eq!(w.issues(doc), [(w.sugar, five, "902".into(), "281".into())]);
}

/// Goods of 600,00 and a service of 240,00 are two revenues (702 and 703, Інструкція № 291), each
/// with its own VAT: 100,00 and 40,00. The VAT events are one per rate: 840,00 with 140,00.
#[test]
fn goods_and_services_are_separate_revenues() {
    let mut w = world();
    let doc = w.with_buyer(
        "trade.sales_invoice",
        "2026-03-05",
        json!({}),
        json!({
            "goods": [{"item": w.sugar, "qty": 5, "price": 120}],
            "services": [{"item": w.delivery, "qty": 1, "price": 240}],
        }),
    );

    assert_eq!(
        w.entries(doc),
        sheet(&[
            ("361", "702", "600.00"),
            ("702", "641", "100.00"),
            ("361", "703", "240.00"),
            ("703", "641", "40.00"),
        ])
    );
    assert_eq!(
        w.movements(doc, "vat_events", &["amountWithVat", "vatAmount"]),
        [(1, vec![a("840.00"), a("140.00")])]
    );
}

/// An advance of 240,00 bore VAT of 40,00 on its date (п. 187.1 «а» ПКУ). The sale of 600,00 takes
/// the advance (Дт 681 Кт 361) and closes its VAT on 643; only the rest, 100 − 40 = 60,00, is a
/// liability of the shipment. The buyer owes 600 − 240 = 360,00.
#[test]
fn a_sale_takes_the_advance_with_its_vat() {
    let mut w = world();
    let payment = w.paid_by_buyer("2026-03-03", "240");
    assert_eq!(
        w.entries(payment),
        sheet(&[("311", "681", "240.00"), ("643", "641", "40.00")])
    );

    let doc = w.with_buyer(
        "trade.sales_invoice",
        "2026-03-05",
        json!({}),
        json!({"goods": [{"item": w.sugar, "qty": 5, "price": 120}]}),
    );

    assert_eq!(
        w.entries(doc),
        sheet(&[
            ("361", "702", "600.00"),
            ("702", "643", "40.00"),
            ("702", "641", "60.00"),
            ("681", "361", "240.00"),
        ])
    );
    assert_eq!(w.t.net(w.org, "361", "2026-03-05"), a("360.00"));
    assert_eq!(w.t.net(w.org, "681", "2026-03-05"), Amount::ZERO);
    assert_eq!(w.t.net(w.org, "643", "2026-03-05"), Amount::ZERO);
}

/// A seller who does not pay VAT books the whole price as revenue and no VAT event.
#[test]
fn a_seller_without_vat_books_the_whole_price() {
    let mut w = world_without_vat();
    let doc = w.with_buyer(
        "trade.sales_invoice",
        "2026-03-05",
        json!({}),
        json!({"goods": [{"item": w.sugar, "qty": 5, "price": 120}]}),
    );

    assert_eq!(w.entries(doc), sheet(&[("361", "702", "600.00")]));
    assert_eq!(w.movements(doc, "vat_events", &["vatAmount"]), []);
}
