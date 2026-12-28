//! The sample module on the real engine: every call its handlers make is served by the core, with
//! its checks and the rights of the user. The other tests of the module run over a test host,
//! which accepts whatever its author wrote.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test code: a failed step stops the test with its message; the rules guard \
              the production code"
)]

use module_host::testing::{TestApp, app};
use sample_module::{ACCOUNT, DIRECTION, PLAN_FACT, PLAN_FACT_GET, PLAN_SET, SampleModule};
use serde_json::{Value, json};

/// An organization with two objects of the module's analytic type, allowed on the account of the
/// fact.
fn books(t: &mut TestApp) -> (String, String, String) {
    let org = t.org("ТОВ «План»").to_string();
    let object = |t: &mut TestApp, name: &str| {
        let item = json!({"name": name, "subtype": DIRECTION, "data": {"org": org}});
        let saved = t.ok(
            "catalog.save",
            json!({"type": "analytic_object", "item": item}),
        );
        saved["id"].as_str().unwrap().to_string()
    };
    let alpha = object(t, "Альфа");
    let beta = object(t, "Бета");
    t.ok(
        "analytics.rule.set",
        json!({"org": org, "validFrom": "2026-01-01",
               "rules": [{"analyticType": DIRECTION, "enabled": true,
                          "accounts": [{"mask": ACCOUNT, "presence": "ALLOWED"}]}]}),
    );
    (org, alpha, beta)
}

/// Дт 23 Кт 631: 1 000,00 on the object and 300,00 without one.
fn post_expenses(t: &mut TestApp, org: &str, object: &str) {
    let doc = json!({"type": "manual_operation", "org": org, "date": "2026-01-20", "header": {},
    "comment": "Витрати за напрямом",
    "tables": {"entries": [
        {"dr": ACCOUNT, "cr": "631", "amount": "1000", "drAnalytics": {DIRECTION: object}},
        {"dr": ACCOUNT, "cr": "631", "amount": "300"},
    ]}});
    t.save_doc(doc, true);
}

/// Альфа: план 1 500,00, факт 1 000,00, відхилення −500,00; Бета: план 400,00, факту немає; без
/// об'єкта: факт 300,00. Разом план 1 900,00, факт 1 300,00, відхилення −600,00.
#[test]
fn the_plan_is_compared_with_the_books_of_the_program() {
    let mut t = app(&SampleModule);
    let (org, alpha, beta) = books(&mut t);
    post_expenses(&mut t, &org, &alpha);
    for (object, amount) in [(&alpha, "1500"), (&beta, "400")] {
        t.ok(
            PLAN_SET,
            json!({"org": org, "costObject": object, "month": "2026-01-20", "amount": amount}),
        );
    }

    let period = json!({"org": org, "from": "2026-01-01", "to": "2026-01-31"});
    let got = t.ok(PLAN_FACT_GET, period.clone());

    assert_eq!(
        got["totals"],
        json!({"plan": "1900.00", "fact": "1300.00", "deviation": "-600.00"}),
        "{got:#}"
    );
    let lines: Vec<&Value> = got["lines"].as_array().unwrap().iter().collect();
    // An object with a plan and no fact is named by its card.
    let planned = lines.iter().find(|l| l["costObject"]["id"] == json!(beta));
    assert_eq!(planned.unwrap()["costObject"]["name"], "Бета", "{got:#}");

    let shown = t.ok("report.run", json!({"code": PLAN_FACT, "params": period}));
    assert_eq!(shown["rows"].as_array().unwrap().len(), 3, "{shown:#}");
}
