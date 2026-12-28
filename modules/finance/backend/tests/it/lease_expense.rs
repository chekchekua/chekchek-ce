//! The cost address of an operating lease in the months closed before the card had its history.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::TestApp;
use module_sdk_ledger::testing::sql::params;
use pretty_assertions::assert_eq;

use crate::common::app;

/// The organization with an office rented for 2026: 12 payments of 6 000,00, the expense on 92.
fn tenant(t: &mut TestApp) -> (Id, Id) {
    let org = t.org("ТОВ «Орендар»");
    t.set_policy(org, "2026-01-01", &AccountingPolicy::default());
    let landlord = t.counterparty("ТОВ «Орендодавець»");
    let lease = t.catalog(
        "contract",
        "Договір оренди № 1",
        json!({
            "org": org, "counterparty": landlord, "kind": "OTHER", "activity": "OPERATING",
            "finKind": "LEASE_IN_OPERATING", "account": "685", "startDate": "2026-01-01",
            "maturityDate": "2026-12-31", "scheduleMethod": "CUSTOM",
            "expense": {"account": "92"}
        }),
    );

    let rows: Vec<Value> = (1..=12)
        .map(|m| json!({"date": format!("2026-{m:02}-05"), "principal": "6000"}))
        .collect();
    let header = json!({"contract": lease});
    t.post_doc(
        "finance.schedule",
        org,
        "2026-01-01",
        header,
        json!({"rows": rows}),
    );
    (org, lease)
}

/// Saves the contract with the expense account `account`.
fn move_expense(t: &mut TestApp, lease: Id, account: &str) {
    let item = t.ok("catalog.get", json!({"type": "contract", "id": lease}));
    let mut data = item["data"].clone();
    data["expense"] = json!({"account": account});
    t.ok(
        "catalog.save",
        json!({"type": "contract", "item": {"id": lease, "name": item["name"], "data": data}}),
    );
}

/// Closes the month and gives the expense account its rent went to.
fn rent_account(t: &mut TestApp, org: Id, period: &str) -> String {
    let month = t.close_month(json!({"org": org, "period": period}));
    let steps = month["steps"].as_array().unwrap();
    let step = steps
        .iter()
        .find(|s| s["code"] == "finance.lease_straight_line")
        .unwrap();
    step["entries"][0]["dr"].as_str().unwrap().to_string()
}

/// A contract changed by a version without the history has no rows of it: a month closed again takes
/// the address of the card, as before. The next change records that address and applies from the
/// first month not recognized.
#[test]
fn a_contract_changed_before_the_history_keeps_the_address_of_the_card() {
    let mut t = app();
    let (org, lease) = tenant(&mut t);
    assert_eq!(rent_account(&mut t, org, "2026-01"), "92");
    assert_eq!(rent_account(&mut t, org, "2026-02"), "92");

    move_expense(&mut t, lease, "93");
    module_sdk_ledger::testing::unguarded(|| {
        t.conn.execute(
            "UPDATE pri_core_catalog_items SET data = json_remove(data, '$.expenseHistory') \
             WHERE id = ?1",
            params![lease.to_string()],
        )
    })
    .unwrap();

    let february = json!({"org": org, "period": "2026-02"});
    t.ok("closing.month.reopen", february);
    assert_eq!(rent_account(&mut t, org, "2026-02"), "93");

    move_expense(&mut t, lease, "949");
    let february = json!({"org": org, "period": "2026-02"});
    t.ok("closing.month.reopen", february);
    assert_eq!(rent_account(&mut t, org, "2026-02"), "93");
    assert_eq!(rent_account(&mut t, org, "2026-03"), "949");
}
