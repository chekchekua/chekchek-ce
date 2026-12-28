//! Entries of the documents of the return with numbers computed by hand: the annual recalculation
//! of the share (п. 199.4 ПКУ, Дт 949 Кт 641) and the fine of a clarifying calculation (п. 50.1 ПКУ,
//! Дт 948 Кт 641).

use crate::common;

use crate::golden_xml::paper_world;
use common::{World, id, triples};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::amount;
use pretty_assertions::assert_eq;

/// February: the taxed supply 3 000,00 and the exempt one 7 000,00 give the share 3 000 / 10 000 =
/// 30 % (п. 199.3 ПКУ: the first period with untaxed supplies). The purchase of 10 000,00 with VAT
/// 2 000,00 for both kinds of supply is charged 2 000 × 70 % = 1 400,00 (п. 199.1 ПКУ).
fn mixed_purchase_of_february() -> World {
    let mut w = World::on("2027-01-15");
    let (sugar, coffee) = (w.sugar, w.coffee);
    w.sell("2026-02-03", &[(sugar, "1", "3600")]);
    w.sell_rate("2026-02-04", sugar, "1", "7000", "EXEMPT");
    // The share is of the supplies as the return shows them: by their tax invoices.
    w.generate_posted("2026-02");
    let receipt = w.buy("2026-02-10", &[(coffee, "1", "12000")]);
    let mut doc = w.t.doc_json(
        "vat.incoming_tax_invoice",
        w.org,
        "2026-02-10",
        json!({"counterparty": w.supplier, "contract": w.purchase, "supplierNumber": "12",
               "supplierDate": "2026-02-10", "registrationDate": "2026-02-10",
               "creditUsage": "MIXED"}),
        json!({"goods": [{"item": coffee, "qty": "1", "price": "10000"}]}),
    );
    doc["basedOn"] = json!(receipt);
    let invoice = w.t.save_doc(doc, true);
    assert_eq!(
        triples(&w.t, id(&invoice["id"])),
        vec![
            ("641".into(), "644".into(), amount("2000")),
            ("949".into(), "641".into(), amount("1400")),
        ]
    );
    w.generate_posted("2026-02");
    w
}

/// Posts the annual recalculation of 2026 and returns its entries.
fn recalculation(w: &mut World) -> Vec<(String, String, Amount)> {
    let doc = w.t.doc_json(
        "vat.share_recalculation",
        w.org,
        "2026-12-31",
        json!({}),
        json!({}),
    );
    // The command «Заповнити» computes the rows; saving does not.
    let filled = w.t.ok("vat.shareRecalculation.fill", json!({"doc": doc}));
    let saved = w.t.save_doc(filled, true);
    assert_eq!(saved["status"], "POSTED", "{saved:#}");
    triples(&w.t, id(&saved["id"]))
}

#[test]
fn a_higher_share_of_the_year_takes_back_the_liabilities() {
    let mut w = mixed_purchase_of_february();
    let sugar = w.sugar;
    w.sell("2026-09-10", &[(sugar, "1", "2400")]);
    w.sell_rate("2026-10-20", sugar, "1", "500", "EXEMPT");
    w.generate_posted("2026-09");
    w.generate_posted("2026-10");
    // The year: 3 000 + 2 000 = 5 000 taxed of 12 500 in all, 40 %. The liabilities have to be
    // 2 000 × 60 % = 1 200,00, that is 200,00 less than charged: a red storno.
    assert_eq!(
        recalculation(&mut w),
        vec![("949".into(), "641".into(), amount("-200"))]
    );
}

#[test]
fn a_lower_share_of_the_year_adds_liabilities() {
    let mut w = mixed_purchase_of_february();
    let sugar = w.sugar;
    w.sell_rate("2026-10-20", sugar, "1", "5000", "EXEMPT");
    w.generate_posted("2026-10");
    // The year: 3 000 taxed of 15 000 in all, 20 %. The liabilities have to be 2 000 × 80 % =
    // 1 600,00, that is 200,00 more than charged.
    assert_eq!(
        recalculation(&mut w),
        vec![("949".into(), "641".into(), amount("200"))]
    );
}

#[test]
fn the_fine_of_a_correction_is_three_per_cent_of_the_underpayment() {
    let mut p = paper_world("2026-03-25");
    // The relief of пп. 69.38 підрозд. 10 розд. XX ПКУ and the martial law ended before the day of
    // the calculation (hypothetically: with them there is no fine).
    for code in ["tax_self_correction_relief", "martial_law"] {
        p.w.t.ok(
            "norms.versions.set",
            json!({"code": code, "validFrom": "2026-03-01", "value": "0", "legalRef": "Приклад"}),
        );
    }
    let paper = p.paper;
    p.w.sell("2026-02-10", &[(paper, "1", "6000")]);
    p.w.generate_posted("2026-02");
    p.w.t.ok(
        "regforms.export",
        json!({"org": p.w.org, "form": "J0200126", "period": "2026-02"}),
    );
    // Entered after the filing: 12 000,00 with VAT 12 000 × 20 / 120 = 2 000,00, not declared.
    p.w.sell("2026-02-20", &[(paper, "1", "12000")]);
    // The new tax invoice falls in the filed month, so the draft of the calculation comes with it.
    let made = p.w.generate_posted("2026-02");
    let draft = made["corrections"][0]["id"].clone();
    assert!(draft.is_string(), "{made:#}");
    let saved = p.w.t.ok("doc.post", json!({"id": draft}));
    // 2 000,00 × 3 % = 60,00 (п. 50.1 ПКУ)
    assert_eq!(
        triples(&p.w.t, id(&draft)),
        vec![("948".into(), "641".into(), amount("60"))],
        "{saved:#}"
    );
}
