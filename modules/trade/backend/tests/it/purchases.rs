//! `trade.purchase_receipt`: goods and services of a supplier.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::amount as a;
use pretty_assertions::assert_eq;

use super::support::{sheet, world, world_without_vat};

/// 10 × 72,00 with VAT = 720,00: VAT 720 × 20 / 120 = 120,00 (п. 194.1.1 ПКУ), the goods at
/// 600,00 (НП(С)БО 9 п. 9: the refundable VAT is not part of the cost).
#[test]
fn goods_are_received_without_their_vat() {
    let mut w = world();
    let doc = w.with_supplier(
        "trade.purchase_receipt",
        "2026-03-02",
        json!({}),
        json!({"goods": [{"item": w.sugar, "qty": 10, "price": 72}]}),
    );

    assert_eq!(
        w.entries(doc),
        sheet(&[("281", "631", "600.00"), ("644", "631", "120.00")])
    );
    assert_eq!(
        w.movements(doc, "stock", &["amount"]),
        [(1, vec![a("600.00")])]
    );
    assert_eq!(
        w.movements(doc, "settlements", &["amount", "vatAmount"]),
        [(1, vec![a("720.00"), a("120.00")])]
    );
    assert_eq!(
        w.movements(doc, "vat_events", &["amountWithVat", "vatAmount"]),
        [(1, vec![a("720.00"), a("120.00")])]
    );
}

/// An organization that does not pay VAT has no tax credit (п. 198.1 ПКУ): the whole 720,00 is the
/// cost of the goods.
#[test]
fn an_organization_without_vat_capitalizes_it() {
    let mut w = world_without_vat();
    let doc = w.with_supplier(
        "trade.purchase_receipt",
        "2026-03-02",
        json!({}),
        json!({"goods": [{"item": w.sugar, "qty": 10, "price": 72}]}),
    );

    assert_eq!(w.entries(doc), sheet(&[("281", "631", "720.00")]));
    assert_eq!(w.movements(doc, "vat_events", &["vatAmount"]), []);
}

/// A service of 240,00 with VAT 40,00 goes to the expenses of the row's account without VAT
/// (НП(С)БО 16 п. 7), and nothing comes to the warehouse.
#[test]
fn a_service_goes_to_expenses() {
    let mut w = world();
    let expense = w.t.by_code("expense_item", "other");
    let doc = w.with_supplier(
        "trade.purchase_receipt",
        "2026-03-02",
        json!({}),
        json!({"services": [{
            "item": w.delivery, "qty": 1, "price": 240,
            "expense": {"account": "93", "analytics": {"expense_item": expense}},
        }]}),
    );

    assert_eq!(
        w.entries(doc),
        sheet(&[("93", "631", "200.00"), ("644", "631", "40.00")])
    );
    assert_eq!(w.movements(doc, "stock", &["amount"]), []);
}
