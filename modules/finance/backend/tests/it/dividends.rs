//! «Нарахування дивідендів»: Дт 443 Кт 671 for each participant, the taxes of an individual
//! withheld on accrual (ПКУ пп. 170.5.4): ПДФО 5 % of the dividends of a profit tax payer
//! (пп. 167.5.2) and the military levy 5 % (пп. 1.3 п. 16¹ підрозд. 10 розд. XX).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::{TestApp, amount};
use pretty_assertions::assert_eq;

use crate::common::{app, entries};

const DIVIDENDS: &str = "finance.dividends_accrual";

fn company(t: &mut TestApp) -> Id {
    let org = t.org("ТОВ «Емітент»");
    t.set_policy(org, "2026-01-01", &AccountingPolicy::default());
    org
}

fn legal(t: &mut TestApp, name: &str, edrpou: &str) -> Id {
    t.catalog(
        "counterparty",
        name,
        json!({"kind": "LEGAL", "edrpou": edrpou}),
    )
}

fn decide(t: &mut TestApp, org: Id, distributed: &str, participants: Value) -> Id {
    t.post_doc(
        DIVIDENDS,
        org,
        "2026-04-20",
        json!({"decision": "Протокол № 1", "profitPeriod": "2025", "distributed": distributed}),
        json!({"participants": participants}),
    )
}

/// 100 000,00: the individual has 60 % = 60 000,00, less 3 000,00 of ПДФО and 3 000,00 of the
/// levy; the legal entity has 40 000,00 and pays its taxes itself.
#[test]
fn the_taxes_are_withheld_from_an_individual_only() {
    let mut t = app();
    let org = company(&mut t);
    let person = t.catalog(
        "counterparty",
        "Учасник Іван Петрович",
        json!({"kind": "PERSON", "edrpou": "3066677781"}),
    );
    let investor = legal(&mut t, "ТОВ «Інвест»", "44000001");

    let doc = decide(
        &mut t,
        org,
        "100000",
        json!([{"counterparty": person, "share": "60"}, {"counterparty": investor, "share": "40"}]),
    );

    assert_eq!(
        t.entry_triples(doc),
        entries(&[
            ("443", "671", "60000"),
            ("671", "641", "3000"),
            ("671", "642", "3000"),
            ("443", "671", "40000"),
        ])
    );
    // 100 000,00 − 6 000,00 are owed to the participants.
    assert_eq!(t.net(org, "671", "2026-04-20"), amount("-94000"));
}

/// 1 000,01 by 33,33 / 33,33 / 33,34 %: 333,30 each of the first two (333,3033), and the last one
/// takes the rest, 333,41, not its own 333,40, so the whole sum of the decision is accrued.
#[test]
fn the_last_participant_takes_the_kopecks_of_the_rounding() {
    let mut t = app();
    let org = company(&mut t);
    let a = legal(&mut t, "ТОВ «Перший»", "44000001");
    let b = legal(&mut t, "ТОВ «Другий»", "44000002");
    let c = legal(&mut t, "ТОВ «Третій»", "44000003");

    let doc = decide(
        &mut t,
        org,
        "1000.01",
        json!([
            {"counterparty": a, "share": "33.33"},
            {"counterparty": b, "share": "33.33"},
            {"counterparty": c, "share": "33.34"}
        ]),
    );

    assert_eq!(
        t.entry_triples(doc),
        entries(&[
            ("443", "671", "333.30"),
            ("443", "671", "333.30"),
            ("443", "671", "333.41"),
        ])
    );
}
