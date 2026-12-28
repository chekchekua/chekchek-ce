//! The cards that the closing step «Перевірка вимог Дія Сіті» reads (`payroll::queries::diia::cards`):
//! every field is judged, a card without its history says so, and an update of the program alone
//! does not take the report away.

use std::collections::BTreeSet;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::unguarded;
use pretty_assertions::assert_eq;

use super::common::*;

const PERIOD: &str = "2026-11";

/// The fields of a card that change what the step writes for a month. `org` chooses the cards: a card
/// moved to another organization leaves the month without it.
const READ: [(&str, &[&str]); 3] = [
    (
        "employee",
        &[
            "contractKind",
            "disabled",
            "dismissalDate",
            "employmentType",
            "esvMinExempt",
            "hireDate",
            "org",
            "person",
        ],
    ),
    (
        "payroll.gph_contract",
        &["employee", "from", "kind", "org", "to"],
    ),
    (
        "payroll.accrual_kind",
        &["diiaPreferential", "esv", "pdfo", "taxOnly"],
    ),
];

/// The other fields: they set the accrual of a document, which the fingerprint of the closing holds,
/// or are read by nothing of the step.
const NOT_READ: [(&str, &[&str]); 3] = [
    (
        "employee",
        &[
            "additionalSeveralGrounds",
            "annualDays",
            "annualDaysBasis",
            "contractEnd",
            "division",
            "esvMinExemptReason",
            "expense",
            "firstHalfSum",
            "iban",
            "indexationBaseMonth",
            "mainJobCertificate",
            "mainJobIndexedIncome",
            "mainRecord",
            "outputRates",
            "partTime",
            "payType",
            "position",
            "probationEnd",
            "psp",
            "pspChildren",
            "pspKind",
            "replacesEmployee",
            "rnokpp",
            "salary",
            "sickPayGround",
            "sickPayPercent",
            "undergroundMining",
            "vacationRights",
            "workRate",
            "workSchedule",
        ],
    ),
    (
        "payroll.gph_contract",
        &[
            "authorContract",
            "breakAfterMonths",
            "breakDays",
            "counterparty",
            "date",
            "expense",
            "feeForm",
            "gigTermination",
            "hourRate",
            "number",
            "paymentOrder",
            "price",
            "royaltyPrice",
            "subject",
            "supplyPlaceAbroad",
        ],
    ),
    (
        "payroll.accrual_kind",
        &[
            "accrualType",
            "alimonyBase",
            "annualExemptLimit",
            "avg100",
            "avg100Other",
            "avg1266",
            "bonusPeriod",
            "class8Account",
            "creditAccount",
            "debitAccount",
            "esvRow",
            "exemptLimit",
            "incomeCode",
            "indexationBase",
            "method",
            "militaryLevy",
            "militaryPay",
            "minWageCompare",
            "naturalCoefficient",
            "pspIncome",
            "unworkedTime",
            "wageFund",
            "wageFundRow",
            "zoCategory",
            "zoCategoryDisabled",
        ],
    ),
];

/// A new field of these cards goes into one of the lists: whoever adds it decides whether a closed
/// month must be closed again after it changes.
#[test]
fn every_field_of_the_cards_is_either_read_or_not() {
    let t = app();
    for ((catalog, read), (_, not_read)) in READ.iter().zip(&NOT_READ) {
        let meta = t.app.catalog_meta(catalog).expect("the catalog");
        let fields: BTreeSet<&str> = meta
            .fields
            .iter()
            .map(|f| f.name.as_str())
            .chain(meta.tables.iter().map(|t| t.name.as_str()))
            .collect();
        let judged: BTreeSet<&str> = read.iter().chain(*not_read).copied().collect();
        let new: Vec<&&str> = fields.difference(&judged).collect();
        let gone: Vec<&&str> = judged.difference(&fields).collect();
        assert!(
            new.is_empty() && gone.is_empty(),
            "{catalog}: new {new:?}, gone {gone:?}"
        );
    }
}

/// A resident with four specialists at 25 000,00 in November 2026, closed: fewer than nine
/// specialists, so 100 000 × (18 % − 5 %) = 13 000,00 is charged.
fn closed_november() -> (TestApp, Id, Id) {
    let mut t = app_on("2026-12-05");
    let org = t.org("ТОВ «Резидент»");
    t.ok(
        "org.diiaCityStatus.set",
        json!({"org": org, "validFrom": "2024-03-14", "resident": true, "statusDate": "2024-03-14"}),
    );
    t.set_rate("EUR", "2026-11-01", "48.00");
    let names = [
        "Андрієнко Андрій",
        "Бондар Богдана",
        "Вакуленко Віктор",
        "Гриценко Галина",
    ];
    let cards: Vec<Id> = names
        .iter()
        .map(|name| {
            employee(
                &mut t,
                org,
                name,
                "25000",
                json!({"hireDate": "2026-11-01", "indexationBaseMonth": PERIOD}),
            )
        })
        .collect();
    let _ = calculate_post(&mut t, org, PERIOD);
    let closed = t.close_month(json!({"org": org, "period": PERIOD}));
    assert_eq!(closed["closed"], json!(true), "{closed}");
    let kept = compliance(&mut t, org);
    assert_eq!(kept["surcharge"], json!("13000.00"), "{kept}");
    assert_eq!(kept["outdated"], json!(false), "{kept}");
    (t, org, cards[3])
}

fn compliance(t: &mut TestApp, org: Id) -> Value {
    t.ok(
        "payroll.diiaCityCompliance.get",
        json!({"org": org, "period": PERIOD}),
    )
}

/// The state of November on «Закриття».
fn november(t: &mut TestApp, org: Id) -> Value {
    t.ok("closing.month.list", json!({"org": org, "year": 2026}))["months"][10].clone()
}

fn save_iban(t: &mut TestApp, card: Id) {
    let mut item = t.ok("catalog.get", json!({"type": "employee", "id": card}));
    item["data"]["iban"] = json!("UA213223130000026007233566001");
    t.ok("catalog.save", json!({"type": "employee", "item": item}));
}

/// The bank account changes nothing; without the earlier version of the card nobody can tell that
/// it was the only change, and the message says so with the way out.
#[test]
fn a_card_without_its_history_is_named_with_the_way_out() {
    let (mut t, org, card) = closed_november();
    save_iban(&mut t, card);
    assert_eq!(november(&mut t, org)["status"], json!("CLOSED"));

    // The base refuses to lose a version; the test damages its own one on purpose.
    unguarded(|| {
        t.conn
            .execute_batch("DROP TRIGGER pri_core_catalog_versions__trg_no_delete;")?;
        t.conn.execute(
            "DELETE FROM pri_core_catalog_versions WHERE item_id = ?1",
            [card.to_string()],
        )
    })
    .expect("the versions of the card");
    let month = november(&mut t, org);
    assert_eq!(month["status"], json!("NEEDS_RECLOSE"), "{month}");
    let note = month["note"]["text"]
        .as_str()
        .expect("the note")
        .to_string();
    assert!(note.contains("в історії змін немає"), "{note}");
    assert!(note.contains("«Гриценко Галина»"), "{note}");
    assert!(note.contains("Вихід: перезакрийте місяць"), "{note}");
    assert_eq!(compliance(&mut t, org)["outdated"], json!(true));

    let closed = t.close_month(json!({"org": org, "period": PERIOD}));
    assert_eq!(closed["closed"], json!(true), "{closed}");
    let kept = compliance(&mut t, org);
    assert_eq!(kept["surcharge"], json!("13000.00"), "{kept}");
    assert_eq!(kept["outdated"], json!(false), "{kept}");
}

/// The accountant may leave a month that only an update of the program changed as it is; its entries
/// and the reports by them stay.
#[test]
fn another_version_of_the_step_does_not_take_the_report_away() {
    let (mut t, org, card) = closed_november();
    let changed = unguarded(|| {
        t.conn.execute(
            "UPDATE pri_core_closing_periods
                SET versions = json_set(versions, '$.\"payroll.diia_city_check\"', 1)
              WHERE period = ?1 AND versions IS NOT NULL",
            [PERIOD],
        )
    })
    .expect("the versions of the steps");
    assert_eq!(changed, 1);
    assert_eq!(november(&mut t, org)["status"], json!("NEEDS_RECLOSE"));
    assert_eq!(compliance(&mut t, org)["outdated"], json!(false));

    // The accountant's own change still counts.
    let mut item = t.ok("catalog.get", json!({"type": "employee", "id": card}));
    item["data"]["employmentType"] = json!("GPH");
    t.ok("catalog.save", json!({"type": "employee", "item": item}));
    assert_eq!(compliance(&mut t, org)["outdated"], json!(true));
}
