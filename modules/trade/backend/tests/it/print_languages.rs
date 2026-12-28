//! Which print forms of the module a nonresident can read.

use std::collections::BTreeSet;

use crate::support::world;

/// The forms in Ukrainian only, with the reason. A form that the counterparty signs or receives is
/// bilingual for a nonresident: the waybill and the act of services were, while the return note, the
/// price adjustment and the offset of the same party printed in Ukrainian. A new form is either
/// `.multilingual()` or listed here.
const UKRAINIAN_ONLY: &[(&str, &str)] = &[
    (
        "trade.goods_receipt",
        "our own receipt; the supplier gives its document",
    ),
    (
        "trade.supplier_invoice_payment_request",
        "an internal request",
    ),
    ("trade.purchase_adjustment_note", "an accounting note"),
    ("trade.additional_costs_allocation", "an accounting note"),
    ("trade.succession_note", "an accounting note"),
    ("trade.debt_acknowledgement_note", "an accounting note"),
    (
        "trade.payable_write_off_act",
        "an act of our own commission",
    ),
    ("trade.customs_summary", "a note to the customs declaration"),
    ("trade.transport_note_1tn", "the statutory form № 1-ТН"),
    (
        "trade.offset_notice",
        "a unilateral notice, translated by hand so far",
    ),
    ("trade.refund_demand", "a demand, translated by hand so far"),
    (
        "trade.debt_transfer_act",
        "a three-party act, translated by hand so far",
    ),
    (
        "trade.claim_assignment_act",
        "an act, translated by hand so far",
    ),
    (
        "trade.debt_adjustment_act",
        "an act, translated by hand so far",
    ),
];

#[test]
fn a_form_for_the_counterparty_has_a_second_language() {
    let world = world();
    let ukrainian: BTreeSet<&str> = world
        .t
        .app
        .print_form_metas()
        .filter(|f| f.code.starts_with("trade.") && f.languages.is_empty())
        .map(|f| f.code.as_str())
        .collect();
    let listed: BTreeSet<&str> = UKRAINIAN_ONLY.iter().map(|(code, _)| *code).collect();
    assert_eq!(ukrainian, listed);
}
