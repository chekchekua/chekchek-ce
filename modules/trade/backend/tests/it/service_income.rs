//! The port `ServiceIncome`: the income of the service rows of a sale and of the changes of its
//! price, which 713 and 719 keep neither by service nor by cost object.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::ports::{CostObjectKey, ServiceIncome, ServiceIncomeRow};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::{amount as a, date};
use pretty_assertions::assert_eq;

use super::support::{World, world};

/// A project that may be a cost object, allowed on 703 and 704.
fn project(w: &mut World) -> Id {
    w.t.ok(
        "catalog.save",
        json!({"type": "analytic_type", "item": {"name": "Проєкт", "data": {
            "nameOne": "Проєкт", "nameMany": "Проєкти", "values": "OWN_LIST",
            "mayBeCostObject": true}}}),
    );
    let saved = w.t.ok(
        "catalog.save",
        json!({"type": "analytic_object", "item": {"name": "Альфа", "subtype": "user.t1",
            "data": {"org": w.org}}}),
    );
    w.t.ok(
        "analytics.rule.set",
        json!({"org": w.org, "validFrom": "2026-01-01", "rules": [
            {"analyticType": "user.t1", "enabled": true, "accounts": [
                {"mask": "703", "presence": "ALLOWED"},
                {"mask": "704", "presence": "ALLOWED"}]}]}),
    );
    saved["id"].as_str().unwrap().parse().unwrap()
}

/// The sale of goods and of three services: 240,00 with VAT on 703 and 120,00 on 719 for the
/// project, 60,00 on 719 without it.
fn sold(w: &mut World, project: Id) -> Id {
    let of_project = json!({"user.t1": project});
    w.with_buyer(
        "trade.sales_invoice",
        "2026-03-05",
        json!({}),
        json!({
            "goods": [{"item": w.sugar, "qty": 5, "price": 120}],
            "services": [
                {"item": w.delivery, "qty": 1, "price": 240, "revenueAccount": "703",
                    "analytics": of_project},
                {"item": w.delivery, "qty": 1, "price": 120, "revenueAccount": "719",
                    "analytics": of_project},
                {"item": w.delivery, "qty": 1, "price": 60, "revenueAccount": "719"},
            ],
        }),
    )
}

/// A change of the prices of the services of `sale`: the rows are `(row of the sale, new price)`.
fn repriced(w: &mut World, sale: Id, date: &str, kind: &str, rows: &[(i64, i64)]) -> Id {
    let services: Vec<Value> = rows
        .iter()
        .map(
            |(line, price)| json!({"item": w.delivery, "saleLine": line, "qty": 1, "price": price}),
        )
        .collect();
    w.t.post_doc(
        "trade.sales_adjustment",
        w.org,
        date,
        json!({"sale": sale, "counterparty": w.buyer, "contract": w.sale, "kind": kind}),
        json!({"services": services}),
    )
}

fn rows(
    w: &World,
    from: &str,
    to: &str,
    only: Option<&BTreeSet<CostObjectKey>>,
) -> Vec<ServiceIncomeRow> {
    w.t.read(|ctx| {
        ctx.port::<dyn ServiceIncome>()
            .expect("the module provides the port")
            .rows(ctx, &w.org, date(from), date(to), only)
    })
}

/// `(document, account, cost object, amount)` of the rows.
fn figures(rows: &[ServiceIncomeRow]) -> Vec<(Id, &str, Option<Id>, Amount)> {
    rows.iter()
        .map(|r| {
            let account = r.account.as_ref().expect("a recognized account");
            (
                r.document,
                account.code(),
                r.key.cost_object().copied(),
                r.amount,
            )
        })
        .collect()
}

/// The turnover of the documents on `accounts` (the credit less the debit): without VAT.
fn turnover(w: &World, docs: &[Id], accounts: &[&str]) -> BTreeMap<String, Amount> {
    let mut out = BTreeMap::new();
    for (dr, cr, amount) in docs.iter().flat_map(|doc| w.entries(*doc)) {
        if accounts.contains(&cr.as_str()) {
            *out.entry(cr).or_default() += amount;
        }
        if accounts.contains(&dr.as_str()) {
            *out.entry(dr).or_default() -= amount;
        }
    }
    out
}

/// Without VAT at 20 %: 240,00 → 200,00; 120,00 → 100,00; 60,00 → 50,00. The goods (500,00 on 702)
/// are no service. The decrease 240,00 → 180,00 is 50,00 on 704 (Інструкція № 291), the decrease
/// 120,00 → 60,00 is 50,00 on 719 itself; the increase 60,00 → 84,00 is 20,00.
#[test]
fn the_rows_name_the_service_and_the_cost_object() {
    let mut w = world();
    let alpha = project(&mut w);
    let sale = sold(&mut w, alpha);
    let lower = repriced(&mut w, sale, "2026-03-12", "DECREASE", &[(1, 180), (2, 60)]);
    let higher = repriced(&mut w, sale, "2026-04-02", "INCREASE", &[(3, 84)]);

    let march = rows(&w, "2026-03-01", "2026-03-31", None);
    assert_eq!(
        figures(&march),
        [
            (sale, "703", Some(alpha), a("200.00")),
            (sale, "719", Some(alpha), a("100.00")),
            (sale, "719", None, a("50.00")),
            (lower, "704", Some(alpha), a("-50.00")),
            (lower, "719", Some(alpha), a("-50.00")),
        ]
    );
    assert_eq!(march[2].key.item(), Some(w.delivery.to_string().as_str()));
    assert!(march.iter().all(|r| r.item.id() == w.delivery));
    assert!(march.iter().all(|r| r.contract.id() == w.sale));

    let all = rows(&w, "2026-01-01", "2026-04-30", None);
    let mut by_account: BTreeMap<String, Amount> = BTreeMap::new();
    for (_, account, _, amount) in figures(&all) {
        *by_account.entry(account.to_string()).or_default() += amount;
    }
    assert_eq!(
        by_account,
        turnover(&w, &[sale, lower, higher], &["703", "704", "719"])
    );
}

/// Only the income of the service without a project: 50,00 of the sale and 20,00 of the increase.
#[test]
fn the_rows_of_the_named_keys() {
    let mut w = world();
    let alpha = project(&mut w);
    let sale = sold(&mut w, alpha);
    let higher = repriced(&mut w, sale, "2026-04-02", "INCREASE", &[(3, 84)]);

    let of_service: BTreeSet<CostObjectKey> = rows(&w, "2026-03-01", "2026-03-31", None)
        .into_iter()
        .map(|r| r.key)
        .filter(|key| key.cost_object().is_none())
        .collect();
    assert_eq!(
        figures(&rows(&w, "2026-01-01", "2026-04-30", Some(&of_service))),
        [
            (sale, "719", None, a("50.00")),
            (higher, "719", None, a("20.00")),
        ]
    );
    assert!(rows(&w, "2026-01-01", "2026-04-30", Some(&BTreeSet::new())).is_empty());
}
