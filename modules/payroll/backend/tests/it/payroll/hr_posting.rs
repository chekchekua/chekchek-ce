//! The entries and the movements of the personnel orders, computed by hand from the norms.

use module_sdk_ledger::prelude::*;
use pretty_assertions::assert_eq;

use super::common::*;

/// Twelve months of an even salary of 36 500.00 before March 2026.
fn even_year(t: &mut TestApp, org: Id, emp: Id) {
    let months = monthly("2025-03", "2026-02");
    let rows: Vec<_> = months
        .iter()
        .map(|m| (m.as_str(), "salary", "36500", 0))
        .collect();
    let _ = history(t, org, "2026-03-01", emp, &rows);
}

/// The compensation of the unused vacation on dismissal (ст. 83 КЗпП, ст. 24 Закону «Про
/// відпустки») by the average of the twelve months before (Порядок № 100, п. 2 абз. 1, п. 7): the
/// order charges and withholds, and the withdrawn order leaves nothing.
#[test]
fn a_dismissal_posts_the_compensation_of_the_unused_vacation() {
    let mut t = app_on("2026-03-31");
    let org = t.org("ТОВ «Звільнення»");
    let emp = veteran(&mut t, org, "Лисенко Ганна Петрівна", "36500");
    even_year(&mut t, org, emp);
    let order = post_hr(
        &mut t,
        "hr.dismissal",
        org,
        "2026-03-31",
        json!({"employee": emp, "dismissalDate": "2026-03-31", "basisCode": "ART38",
            "unusedVacationDays": 10}),
    );
    // 12 × 36 500 = 438 000; 01.03.2025–28.02.2026 is 365 days; 438 000 / 365 = 1 200.00 a day;
    // 10 days are 12 000.00. ПДФО 18 % (п. 167.1 ПКУ) = 2 160.00; ВЗ 5 % (п. 16-1 підрозд. 10
    // розд. ХХ ПКУ) = 600.00; to pay 12 000 − 2 160 − 600 = 9 240.00.
    assert_eq!(
        sorted_entries(&t, order),
        vec![
            ("661".into(), "641".into(), a("2160.00")),
            ("661".into(), "642".into(), a("600.00")),
            ("92".into(), "661".into(), a("12000.00")),
        ]
    );
    assert_eq!(t.net(org, "661", "2026-03-31"), a("-9240.00"));
    let _ = t.ok("doc.unpost", json!({"id": order}));
    assert_eq!(t.net(org, "661", "2026-03-31"), a("0"));
    assert_eq!(t.net(org, "641", "2026-03-31"), a("0"));
}

/// The severance of one average monthly wage on a reduction of staff (п. 1 ч. 1 ст. 40, ст. 44
/// КЗпП): the average of the two months before (Порядок № 100, п. 2 абз. 3, п. 8), owed on 663.
#[test]
fn a_reduction_of_staff_posts_the_severance_of_a_monthly_average() {
    let mut t = app_on("2026-03-31");
    let org = t.org("ТОВ «Скорочення»");
    let emp = veteran(&mut t, org, "Гончар Степан Іванович", "36500");
    even_year(&mut t, org, emp);
    let order = post_hr(
        &mut t,
        "hr.dismissal",
        org,
        "2026-03-31",
        json!({"employee": emp, "dismissalDate": "2026-03-31", "basisCode": "ART40_P1",
            "reason": "Скорочення штату", "severanceMonths": 1, "unusedVacationDays": 0}),
    );
    // January has 22 working days, February 20: 73 000 / 42 is a day, 42 / 2 = 21 days a month,
    // 73 000 / 42 × 21 = 36 500.00. ПДФО 18 % = 6 570.00, ВЗ 5 % = 1 825.00.
    assert_eq!(
        sorted_entries(&t, order),
        vec![
            ("663".into(), "641".into(), a("6570.00")),
            ("663".into(), "642".into(), a("1825.00")),
            ("92".into(), "663".into(), a("36500.00")),
        ]
    );
}

/// The bonus of an incentive order is charged by the payroll of its month: the order itself makes
/// no entries.
#[test]
fn the_bonus_of_an_incentive_order_is_charged_by_the_payroll_of_its_month() {
    let mut t = app_on("2026-03-31");
    let org = t.org("ТОВ «Заохочення»");
    let emp = veteran(&mut t, org, "Ткаченко Юрій Павлович", "20000");
    let order = t.post_doc(
        "hr.incentive_order",
        org,
        "2026-03-10",
        json!({}),
        json!({"rows": [{"employee": emp, "kind": "BONUS", "reason": "за підсумками кварталу",
            "amount": "5000"}]}),
    );
    assert_eq!(sorted_entries(&t, order), vec![]);
    let payroll = calculate_post(&mut t, org, "2026-03");
    assert_eq!(sum_kind(&t, &payroll, emp, "bonus"), a("5000.00"));
    // The whole month is worked: 20 000 + 5 000 = 25 000. ПДФО 18 % = 4 500.00, ВЗ 5 % = 1 250.00,
    // ЄСВ 22 % (ч. 5 ст. 8 Закону № 2464-VI) = 5 500.00, to pay 25 000 − 4 500 − 1 250 = 19 250.00.
    assert_eq!(t.net(org, "92", "2026-03-31"), a("30500.00"));
    assert_eq!(t.net(org, "661", "2026-03-31"), a("-19250.00"));
    assert_eq!(t.net(org, "641", "2026-03-31"), a("-4500.00"));
    assert_eq!(t.net(org, "642", "2026-03-31"), a("-1250.00"));
    assert_eq!(t.net(org, "651", "2026-03-31"), a("-5500.00"));
}

/// The opening balance of a vacation and the vacation itself move the days of the working year:
/// 24 calendar days a year (ч. 1 ст. 6 Закону «Про відпустки»).
#[test]
fn an_opening_balance_and_a_vacation_move_the_days_of_the_working_year() {
    let mut t = app_on("2026-03-31");
    let org = t.org("ТОВ «Залишки відпусток»");
    let emp = veteran(&mut t, org, "Савченко Ірина Олегівна", "36500");
    even_year(&mut t, org, emp);
    let _ = t.post_doc(
        "hr.vacation_opening",
        org,
        "2026-03-01",
        json!({}),
        json!({"rows": [{"employee": emp, "kind": "ANNUAL", "workYear": "2025-01-01", "days": -9,
            "note": "Використано до початку обліку в програмі"}]}),
    );
    let _ = vacation(&mut t, org, emp, "2026-03-16", "2026-03-25");
    let rights = t.ok(
        "hr.vacationRights.get",
        json!({"org": org, "employee": emp, "date": "2026-03-31"}),
    );
    let year = &rights["workYears"][0];
    assert_eq!(year["from"], "2025-01-01");
    // 24 − 9 used before the program − 10 of the vacation (16–25 March) = 5
    let annual = &year["kinds"][0];
    assert_eq!(annual["kind"], "ANNUAL");
    let days = |field: &str| -> Decimal { annual[field].as_str().unwrap().parse().unwrap() };
    assert_eq!(days("opening"), Decimal::from(-9));
    assert_eq!(days("used"), Decimal::from(10));
    assert_eq!(days("balance"), Decimal::from(5));
}
