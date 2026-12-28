//! The simplified statements of a small enterprise from its entries, with the module alone in the
//! application. The figures are computed by hand from НП(С)БО 25: thousands of hryvnias with one
//! decimal.

use std::collections::BTreeMap;

use mod_statements::StatementsModule;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::TestApp;
use rust_decimal_macros::dec;

/// The first quarter of 2026, the first of the enterprise:
/// * the owners paid the registered capital: Дт 311 Кт 401 100 000,00;
/// * services sold on credit: Дт 361 Кт 703 30 000,00;
/// * services of the office received on credit: Дт 92 Кт 631 12 040,00.
fn first_quarter() -> (TestApp, Id) {
    let mut t = TestApp::builder()
        .platform(module_sdk_ledger::xml::RegformsModule)
        .module(StatementsModule)
        .build();
    let org = t.org("ТОВ «Новий сервіс»");
    t.manual(
        org,
        "2026-02-10",
        &[
            ("311", "401", "100000"),
            ("361", "703", "30000"),
            ("92", "631", "12040"),
        ],
    );
    (t, org)
}

/// The presented values of `column` by line of the form.
fn presented(t: &mut TestApp, org: Id, form: &str, column: &str) -> BTreeMap<String, String> {
    let view = t.ok(
        "statements.form.get",
        json!({"org": org, "form": form, "to": "2026-03-31"}),
    );
    view["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| {
            let value = l["presented"][column].as_str()?;
            Some((l["code"].as_str()?.to_string(), value.to_string()))
        })
        .collect()
}

fn check(values: &BTreeMap<String, String>, expected: &[(&str, Decimal)]) {
    for (line, want) in expected {
        let got: Decimal = values[*line].parse().unwrap();
        assert_eq!(got, *want, "line {line}: {values:#?}");
    }
}

/// НП(С)БО 25 розд. III: the net revenue is 30,0 (line 2000), the administrative expenses are in the
/// other operating expenses, 12,04 → 12,0 (line 2180), and the result is 30 000,00 − 12 040,00 =
/// 17 960,00 → 18,0 (lines 2290 and 2350; no profit tax is accrued).
#[test]
fn the_income_statement_of_the_first_quarter() {
    let (mut t, org) = first_quarter();
    let values = presented(&mut t, org, "2-м", "current");
    check(
        &values,
        &[
            ("2000", dec!(30.0)),
            ("2180", dec!(12.0)),
            ("2290", dec!(18.0)),
            ("2350", dec!(18.0)),
        ],
    );
}

/// НП(С)БО 25 розд. II: the money 100,0 (1165) and the receivables for services 30,0 (1125) make the
/// balance 130,0; the registered capital 100,0 (1400), the retained earnings with the result not
/// closed yet 17,96 → 18,0 (1420) and the payables for services 12,04 → 12,0 (1615) make the same
/// 130,0. The beginning of the first year is empty.
#[test]
fn the_balance_sheet_of_the_first_quarter() {
    let (mut t, org) = first_quarter();
    let values = presented(&mut t, org, "1-м", "end");
    check(
        &values,
        &[
            ("1125", dec!(30.0)),
            ("1165", dec!(100.0)),
            ("1300", dec!(130.0)),
            ("1400", dec!(100.0)),
            ("1420", dec!(18.0)),
            ("1615", dec!(12.0)),
            ("1900", dec!(130.0)),
        ],
    );
    let begin = presented(&mut t, org, "1-м", "begin");
    check(&begin, &[("1300", dec!(0)), ("1900", dec!(0))]);
}
