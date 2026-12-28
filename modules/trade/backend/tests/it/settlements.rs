//! `trade.debt_offset`: mutual debts with one counterparty.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::amount as a;
use module_sdk_ledger::typed::Ref;
use pretty_assertions::assert_eq;

use super::support::{sheet, world};

/// The buyer owes 600,00 for goods and sold goods for 720,00 himself. The offset of 400,00 closes
/// both debts by that sum (ст. 601 ЦКУ): he owes 200,00, the organization owes 320,00.
#[test]
fn an_offset_closes_both_debts() {
    let mut w = world();
    w.with_buyer(
        "trade.sales_invoice",
        "2026-03-05",
        json!({}),
        json!({"goods": [{"item": w.sugar, "qty": 5, "price": 120}]}),
    );
    let purchase = w.t.contract(w.org, Ref::new(w.buyer), "PURCHASE");
    w.with_supplier(
        "trade.purchase_receipt",
        "2026-03-06",
        json!({"counterparty": w.buyer, "contract": purchase}),
        json!({"goods": [{"item": w.sugar, "qty": 10, "price": 72}]}),
    );
    let doc = w.t.post_doc(
        "trade.debt_offset",
        w.org,
        "2026-03-20",
        json!({
            "counterparty": w.buyer, "customerContract": w.sale, "supplierContract": purchase,
            "amount": 400,
        }),
        json!({}),
    );

    assert_eq!(w.entries(doc), sheet(&[("631", "361", "400.00")]));
    assert_eq!(w.t.net(w.org, "361", "2026-03-20"), a("200.00"));
    assert_eq!(w.t.net(w.org, "631", "2026-03-20"), a("-320.00"));
}
