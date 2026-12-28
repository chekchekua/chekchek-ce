//! `trade.sales_adjustment`: a change of the price of goods already sold.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::amount as a;
use pretty_assertions::assert_eq;

use super::support::{sheet, world};

/// The price of 5 units falls from 120,00 to 108,00: 600 − 540 = 60,00 of the revenue go through
/// 704 (НП(С)БО 15), and their VAT of 60 × 20 / 120 = 10,00 waits on 643 for the registered
/// adjustment (п. 192.1 ПКУ). The buyer owes 540,00.
#[test]
fn a_lower_price_lowers_the_revenue_and_its_vat() {
    let mut w = world();
    let sale = w.with_buyer(
        "trade.sales_invoice",
        "2026-03-05",
        json!({}),
        json!({"goods": [{"item": w.sugar, "qty": 5, "price": 120}]}),
    );
    let doc = w.t.post_doc(
        "trade.sales_adjustment",
        w.org,
        "2026-03-12",
        json!({"sale": sale, "counterparty": w.buyer, "contract": w.sale}),
        json!({"goods": [{"item": w.sugar, "saleLine": 1, "qty": 5, "price": 108}]}),
    );

    assert_eq!(
        w.entries(doc),
        sheet(&[("704", "361", "60.00"), ("643", "704", "10.00")])
    );
    assert_eq!(
        w.movements(doc, "settlements", &["amount", "vatAmount"]),
        [(-1, vec![a("60.00"), a("10.00")])]
    );
    assert_eq!(w.t.net(w.org, "361", "2026-03-12"), a("540.00"));
}
