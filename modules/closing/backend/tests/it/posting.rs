//! The entries of the module's own documents and steps, with the module alone in the application:
//! the amounts are computed by hand from the norm named in each test. The scenarios with the other
//! modules are accounting cases.

use mod_closing::ClosingModule;
use module_sdk_ledger::ports::{IncomeStatementTotals, IncomeTotals};
use module_sdk_ledger::posting::PostingReads;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::Drill;
use module_sdk_ledger::testing::TestApp;

/// The provider of the income statement that the module requires. The tests close no year, so its
/// totals are zero.
struct NoStatements;

impl IncomeStatementTotals for NoStatements {
    fn totals(&self, _: &dyn PostingReads, _: &Id, _: Date, _: Date) -> Result<IncomeTotals> {
        Ok(IncomeTotals {
            income: Amount::ZERO,
            expenses: Amount::ZERO,
            result_before_tax: Amount::ZERO,
        })
    }

    fn report(&self, org: &Id, from: Date, to: Date) -> Drill {
        Drill::report(
            "test_income",
            module_sdk_ledger::report::std_params(org, from, to, json!({})),
        )
    }
}

fn app() -> TestApp {
    TestApp::builder()
        .platform(module_sdk_ledger::xml::RegformsModule)
        .module(ClosingModule)
        .today("2026-07-10".parse().unwrap())
        .configure(|m| {
            m.contribute::<dyn IncomeStatementTotals>(NoStatements);
        })
        .build()
}

fn contract(t: &mut TestApp, org: Id, counterparty: Id, name: &str, kind: &str) -> Id {
    t.catalog(
        "contract",
        name,
        json!({"org": org, "counterparty": counterparty, "kind": kind}),
    )
}

/// Posts a manual operation, whose comment is required.
fn entries(t: &mut TestApp, org: Id, date: &str, comment: &str, entries: Value) {
    let tables = json!({"entries": entries});
    let mut doc = t.doc_json("manual_operation", org, date, json!({}), tables);
    doc["comment"] = json!(comment);
    t.save_doc(doc, true);
}

fn amount(v: &str) -> Amount {
    v.parse().unwrap()
}

/// A debtor with 12 000,00 under two contracts (7 000,00 and 5 000,00) and a reserve of 7 000,00.
struct Debtor {
    org: Id,
    debtor: Id,
    first: Id,
    second: Id,
}

fn debtor(t: &mut TestApp) -> Debtor {
    let org = t.org("ТОВ «Кредитор»");
    let debtor = t.counterparty("ТОВ «Боржник»");
    let first = contract(t, org, debtor, "Договір № 1", "SALE");
    let second = contract(t, org, debtor, "Договір № 2", "SALE");
    entries(
        t,
        org,
        "2026-03-02",
        "Борг покупця і резерв",
        json!([
            {"dr": "361", "cr": "703", "amount": "7000", "drSub1": debtor, "drSub2": first},
            {"dr": "361", "cr": "703", "amount": "5000", "drSub1": debtor, "drSub2": second},
            {"dr": "944", "cr": "38", "amount": "7000", "crSub1": debtor},
        ]),
    );
    Debtor {
        org,
        debtor,
        first,
        second,
    }
}

/// НП(С)БО 10 п. 11: a bad debt is written off with the reserve going down by it, and what the
/// reserve does not cover goes to the other operating expenses. The debt of 12 000,00 against the
/// reserve of 7 000,00: Дт 38 Кт 361 7 000,00 and Дт 944 Кт 361 5 000,00. The debt and the reserve
/// are then zero, and 944 has the whole loss: 7 000,00 of the reserve + 5 000,00 = 12 000,00.
#[test]
fn a_bad_debt_uses_the_reserve_and_the_rest_goes_to_the_expenses() {
    let mut t = app();
    let d = debtor(&mut t);
    let act = t.post_doc(
        "closing.bad_debt_writeoff",
        d.org,
        "2026-06-30",
        json!({"basis": "Витяг з ЄДР про припинення боржника"}),
        json!({"debts": [
            {"account": "361", "counterparty": d.debtor, "contract": d.first, "amount": "7000",
             "writeoffSource": "RESERVE", "badDebtSign": "Z"},
            {"account": "361", "counterparty": d.debtor, "contract": d.second, "amount": "5000",
             "writeoffSource": "EXPENSE", "badDebtSign": "Z"},
        ]}),
    );
    assert_eq!(
        t.entry_triples(act),
        [("38", "361", "7000"), ("944", "361", "5000")].map(|(dr, cr, v)| (
            dr.to_string(),
            cr.to_string(),
            amount(v)
        ))
    );
    for (account, balance) in [("361", "0"), ("38", "0"), ("944", "12000")] {
        assert_eq!(
            t.net(d.org, account, "2026-06-30"),
            amount(balance),
            "{account}"
        );
    }
}

/// The reserve of the debtor is 7 000,00: two rows at its expense, 7 000,00 + 5 000,00, are refused
/// together, with the error at the last of them, and nothing is written.
#[test]
fn a_writeoff_above_the_reserve_of_the_debtor_is_refused() {
    let mut t = app();
    let d = debtor(&mut t);
    let row = |contract: Id, amount: &str| {
        json!({"account": "361", "counterparty": d.debtor, "contract": contract,
               "amount": amount, "writeoffSource": "RESERVE", "badDebtSign": "Z"})
    };
    let doc = t.doc_json(
        "closing.bad_debt_writeoff",
        d.org,
        "2026-06-30",
        json!({}),
        json!({"debts": [row(d.first, "7000"), row(d.second, "5000")]}),
    );
    let err = t.err("doc.save", json!({"doc": doc, "post": true}));
    assert_eq!(err.code, 1001, "{}", err.message);
    let fields = err.data.to_string();
    assert!(fields.contains("debts[1].amount"), "{fields}");
    assert!(!fields.contains("debts[0]"), "{fields}");
    assert!(
        fields.contains("перевищує залишок резерву сумнівних боргів"),
        "{fields}"
    );
    assert_eq!(t.net(d.org, "361", "2026-06-30"), amount("12000"));
}

/// НП(С)БО 1, balance sheet: the part of a long-term debt repayable within twelve months after the
/// balance date is current (Інструкція № 291, 611). The loan of 60 000,00 is repaid on 31.03.2027
/// (25 000,00), 01.04.2027 (10 000,00) and 31.03.2028 (25 000,00). On 31.03.2026 the horizon ends on
/// 31.03.2027 and includes that day only: Дт 501 Кт 611 25 000,00, so 501 keeps 35 000,00.
#[test]
fn the_part_of_a_loan_due_within_twelve_months_becomes_current() {
    let mut t = app();
    let org = t.org("ТОВ «Позичальник»");
    let bank = t.counterparty("АТ «Тестбанк»");
    let loan = contract(&mut t, org, bank, "Кредитний договір", "OTHER");
    entries(
        &mut t,
        org,
        "2026-01-15",
        "Отримано кредит",
        json!([
            {"dr": "311", "cr": "501", "amount": "60000", "crSub1": bank, "crSub2": loan},
        ]),
    );
    let schedule = t.post_doc(
        "closing.loan_schedule",
        org,
        "2026-01-15",
        json!({"account": "501", "counterparty": bank, "contract": loan}),
        json!({"payments": [
            {"dueDate": "2027-03-31", "amount": "25000"},
            {"dueDate": "2027-04-01", "amount": "10000"},
            {"dueDate": "2028-03-31", "amount": "25000"},
        ]}),
    );
    // The schedule is the basis of the step and posts nothing by itself.
    assert!(t.entry_triples(schedule).is_empty());

    for period in ["2026-01", "2026-02", "2026-03"] {
        let r = t.close_month(json!({"org": org, "period": period}));
        assert_eq!(r["closed"], true, "{r:#}");
    }
    // The liabilities are credit balances: net = debit − credit.
    assert_eq!(t.net(org, "611", "2026-02-28"), Amount::ZERO);
    assert_eq!(t.net(org, "611", "2026-03-31"), amount("-25000"));
    assert_eq!(t.net(org, "501", "2026-03-31"), amount("-35000"));
}
