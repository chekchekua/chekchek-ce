//! The split of a payment under a loan: the interest up to the payment date first, then the
//! principal (ЦКУ ст. 534). The loan of the tests is 120 000,00 at 18,25 % a year by the actual
//! days of a year of 365, so a day of the whole principal costs 120 000 × 18,25 % / 365 = 60,00.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::TestApp;
use pretty_assertions::assert_eq;

use crate::common::{LOAN_IN, LOAN_OUT, app, entries};

/// The organization with the loan received on 1 January 2026: 120 000,00.
fn borrower(t: &mut TestApp) -> (Id, Id) {
    let org = t.org("ТОВ «Позичальник»");
    t.set_policy(org, "2026-01-01", &AccountingPolicy::default());
    let bank = t.counterparty("АТ «Тестбанк»");
    let loan = t.catalog(
        "contract",
        "Кредитний договір № 1",
        json!({
            "org": org, "counterparty": bank, "kind": "OTHER", "activity": "FINANCING",
            "finKind": "LOAN_RECEIVED", "account": "601", "principal": "120000",
            "rate": "18.25", "dayCount": "ACT_365", "startDate": "2026-01-01",
            "maturityDate": "2026-12-01", "scheduleMethod": "BULLET"
        }),
    );
    let received = pay(t, LOAN_IN, org, loan, "2026-01-01", "120000");
    assert_eq!(
        t.entry_triples(received),
        entries(&[("401", "601", "120000")])
    );
    (org, loan)
}

fn pay(t: &mut TestApp, ty: &str, org: Id, loan: Id, on: &str, amount: &str) -> Id {
    let header = json!({"contract": loan, "amount": amount});
    t.post_doc(ty, org, on, header, json!({}))
}

/// 31 January: the days of 1–30 January, the day of the payment is not charged: 30 × 60,00 =
/// 1 800,00 of interest, and 50 000,00 − 1 800,00 = 48 200,00 of the principal.
#[test]
fn a_repayment_covers_the_interest_and_then_the_principal() {
    let mut t = app();
    let (org, loan) = borrower(&mut t);

    let paid = pay(&mut t, LOAN_OUT, org, loan, "2026-01-31", "50000");

    assert_eq!(
        t.entry_triples(paid),
        entries(&[
            ("951", "684", "1800"),
            ("684", "401", "1800"),
            ("601", "401", "48200"),
        ])
    );
}

/// 11 January: 10 days cost 600,00, and a payment of 250,00 is all interest. The next payment, on
/// 21 January, finds 350,00 of it unpaid and 10 more days (600,00).
#[test]
fn a_payment_below_the_interest_leaves_the_principal() {
    let mut t = app();
    let (org, loan) = borrower(&mut t);

    let first = pay(&mut t, LOAN_OUT, org, loan, "2026-01-11", "250");
    let second = pay(&mut t, LOAN_OUT, org, loan, "2026-01-21", "1000");

    assert_eq!(
        t.entry_triples(first),
        entries(&[("951", "684", "600"), ("684", "401", "250")])
    );
    assert_eq!(
        t.entry_triples(second),
        entries(&[
            ("951", "684", "600"),
            ("684", "401", "950"),
            ("601", "401", "50"),
        ])
    );
}

/// On 11 January the debt is 120 000,00 + 600,00: a larger payment is refused with both parts
/// named.
#[test]
fn a_payment_above_the_debt_is_refused() {
    let mut t = app();
    let (org, loan) = borrower(&mut t);

    let header = json!({"contract": loan, "amount": "120600.01"});
    let doc = t.doc_json(LOAN_OUT, org, "2026-01-11", header, json!({}));
    let err = t.err("doc.save", json!({"doc": doc, "post": true}));

    assert_eq!(err.code, 1001, "{}", err.message);
    let text = format!("{} {}", err.message, err.data).replace('\u{a0}', " ");
    assert!(
        text.contains("120 600,00") && text.contains("відсотки 600,00"),
        "{text}"
    );
}

/// The limit of a credit line: what is owed never exceeds the amount of the contract.
#[test]
fn a_drawing_above_the_limit_is_refused() {
    let mut t = app();
    let (org, loan) = borrower(&mut t);

    let header = json!({"contract": loan, "amount": "0.01"});
    let doc = t.doc_json(LOAN_IN, org, "2026-01-02", header, json!({}));
    let err = t.err("doc.save", json!({"doc": doc, "post": true}));

    assert_eq!(err.code, 1001, "{}", err.message);
    let text = format!("{} {}", err.message, err.data).replace('\u{a0}', " ");
    assert!(text.contains("перевищує ліміт"), "{text}");
}
