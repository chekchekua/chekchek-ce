//! Entries of the asset documents over a whole scenario, with the amounts computed by hand from the
//! norms: a sale that takes the buyer's advance, and an improvement with the depreciation after it.

use crate::common::*;
use module_sdk_ledger::prelude::*;
use pretty_assertions::assert_eq;

/// The buyer paid 12 000,00 before the sale (ПДВ 12 000 / 6 = 2 000,00, the first event of
/// п. 187.1 ПКУ). The sale at 36 000,00 + ПДВ 7 200,00 = 43 200,00 takes the advance, and the
/// liability of the sale is 7 200 − 2 000 = 5 200,00.
#[test]
fn a_sale_takes_the_advance_and_its_vat() {
    let mut f = fx();
    f.t.post_doc(
        "opening_balance",
        f.org,
        "2025-12-31",
        json!({}),
        json!({"settlements": [{"counterparty": f.buyer, "contract": f.sale, "side": "CUSTOMER",
                                "amount": "-12000", "vatAmount": "2000"}]}),
    );
    let asset = f.acquire("Сервер", json!({}), "36000", "2026-01-05", "2026-01-15");

    let sale = f.t.post_doc(
        "assets.disposal",
        f.org,
        "2026-02-10",
        json!({"kind": "SALE", "counterparty": f.buyer, "contract": f.sale, "debtAccount": "361"}),
        json!({"assets": [{"asset": asset, "amount": "36000", "vatRate": "20"}]}),
    );

    assert_eq!(
        f.t.entry_triples(sale),
        vec![
            // 36 000 / 36 months: the month of the disposal is depreciated (НП(С)БО 7 п. 29).
            tr("92", "131", "1000.00"),
            tr("131", "104", "1000.00"),
            tr("286", "104", "35000.00"),
            tr("943", "286", "35000.00"),
            tr("361", "712", "43200.00"),
            tr("681", "361", "12000.00"),
            tr("712", "643", "2000.00"),
            tr("712", "641", "5200.00"),
            // The price equals the residual value on 01.02 (36 000,00): no tax base above it
            // (п. 188.1 ПКУ).
        ]
    );
    // 43 200 − 12 000 is still owed.
    assert_eq!(f.t.net(f.org, "361", "2026-02-28"), a("31200.00"));
    assert_eq!(f.t.net(f.org, "681", "2026-02-28"), Amount::ZERO);
}

/// НП(С)БО 7 п. 14: an improvement raises the initial cost. From the next month, the new carrying
/// amount is spread over the months left.
#[test]
fn an_improvement_is_depreciated_over_the_months_left() {
    let mut f = fx();
    let asset = f.acquire("Прес", json!({}), "36000", "2026-01-05", "2026-01-15");
    f.close_range("2026-02", "2026-02");
    assert_eq!(f.closing_amount("2026-02", asset), a("1000.00"));

    f.receive("2026-03-10", &[(asset, "7000", "20")]);
    let improvement = f.t.post_doc(
        "assets.improvement",
        f.org,
        "2026-03-20",
        json!({"kind": "MODERNIZATION"}),
        json!({"assets": [{"asset": asset}]}),
    );
    assert_eq!(
        f.t.entry_triples(improvement),
        vec![tr("104", "152", "7000.00")]
    );

    f.close_range("2026-03", "2026-04");
    // March is still of the former cost.
    assert_eq!(f.closing_amount("2026-03", asset), a("1000.00"));
    // (36 000 + 7 000 − 2 000) / (36 − 2) = 41 000 / 34 = 1 205,88.
    assert_eq!(f.closing_amount("2026-04", asset), a("1205.88"));
}
