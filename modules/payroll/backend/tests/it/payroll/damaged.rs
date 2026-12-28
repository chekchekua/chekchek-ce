//! A record of the base that does not read (a damaged base, a value of another version) is the
//! error of the calculation or of the report that needs it. Left out without a word it would
//! change the sums: a tax charged for the second time, hours and people missing from a total.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::unguarded;

use super::common::*;

/// A movement of the ЄСВ of February does not read: the salary of February is decreased by an
/// order entered in March, and the payroll of March takes the contribution back from what is
/// already charged. Without the movement it would charge February once more: 18 000 × 22 % =
/// 3 960.00 instead of −440.00.
#[test]
fn a_tax_movement_that_does_not_read_is_an_error_not_a_contribution_charged_twice() {
    let mut t = app();
    let org = t.org("ТОВ «Пошкоджений рух»");
    let emp = veteran(&mut t, org, "Мельник Тарас Ігорович", "20000");
    let _ = calculate_post(&mut t, org, "2026-01");
    let _ = calculate_post(&mut t, org, "2026-02");
    let _ = post_hr(
        &mut t,
        "hr.transfer",
        org,
        "2026-03-05",
        json!({"employee": emp, "effectiveDate": "2026-02-01", "kind": "SALARY_CHANGE", "salary": "18000"}),
    );
    let march = json!({"org": org, "period": "2026-03"});
    // 18 000 × 22 % − 20 000 × 22 % = 3 960 − 4 400 = −440.00
    let read = t.ok("payroll.preview", march.clone());
    assert_eq!(esv_line(&read, emp, "2026-02")["esv"], "-440.00");
    let damaged = unguarded(|| {
        t.conn.execute(
            "UPDATE led_core_reg_movements SET d4 = 'не ознака'
              WHERE register = 'payroll.taxes' AND d1 = ?1 AND d2 = 'ESV'",
            [emp.to_string()],
        )
    })
    .expect("the movements of the base");
    assert_eq!(damaged, 2, "the contributions of January and February");
    let read = t.call("payroll.preview", march);
    assert!(read.is_err(), "the movement is left out: {read:?}");
}

/// The card of a worker of the posted timesheet does not read (a rate that is no number): the
/// report of the working time and the grid of the timesheet name the error instead of the hours
/// of the others.
#[test]
fn a_card_that_does_not_read_is_the_error_of_the_hours_not_a_missing_worker() {
    let mut t = app_on("2026-11-30");
    let org = t.org("ТОВ «Пошкоджена картка»");
    let _ = veteran(&mut t, org, "Бондар Анна Іванівна", "30000");
    let bad = veteran(&mut t, org, "Дорошенко Петро Іванович", "30000");
    let filled = t.ok(
        "hr.timeSheet.fill",
        json!({"doc": {"type": "hr.time_sheet", "org": org, "date": "2026-11-30",
                       "header": {"period": "2026-11", "mode": "FULL"}}}),
    );
    let sheet = t.save_doc(filled, true);
    let calls = [
        ("hr.timeSheetGrid.get", json!({"doc": sheet["id"]})),
        (
            "report.run",
            json!({"code": "hr.work_time_usage",
                   "params": {"org": org, "from": "2026-11-01", "to": "2026-11-30"}}),
        ),
    ];
    for (method, params) in &calls {
        let read = t.call(method, params.clone());
        assert!(read.is_ok(), "{method}: {read:?}");
    }
    unguarded(|| {
        t.conn.execute(
            "UPDATE pri_core_catalog_items SET data = json_set(data, '$.workRate', 'ціла') WHERE id = ?1",
            [bad.to_string()],
        )
    })
    .expect("the card of the base");
    for (method, params) in calls {
        let read = t.call(method, params);
        assert!(read.is_err(), "{method} left the worker out: {read:?}");
    }
}

/// A personnel report, screen or check that needs the card of an employee whose card does not read
/// names the error: a list without the person would look complete.
#[test]
fn a_card_that_does_not_read_is_the_error_of_the_personnel_records() {
    let mut t = app_on("2026-11-30");
    let org = t.org("ТОВ «Пошкоджена картка кадрів»");
    let _ = veteran(&mut t, org, "Бондар Анна Іванівна", "30000");
    let bad = employee(
        &mut t,
        org,
        "Дорошенко Петро Іванович",
        "30000",
        json!({"hireDate": null}),
    );
    let _ = post_hr(
        &mut t,
        "hr.hire",
        org,
        "2026-11-02",
        json!({"employee": bad, "startDate": "2026-11-02", "salary": "30000", "workRate": "1"}),
    );
    let on = json!({"org": org, "date": "2026-11-30"});
    let of = json!({"org": org, "employee": bad, "date": "2026-11-30"});
    let range = json!({"org": org, "from": "2026-11-01", "to": "2026-11-30"});
    let report = |code: &str, params: &Value| json!({"code": code, "params": params});
    let cell = json!({"employee": bad, "date": "2026-11-03", "code": "Р", "hours": "8"});
    let sheet = json!({"type": "hr.time_sheet", "org": org, "date": "2026-11-30",
        "header": {"period": "2026-11", "mode": "FULL"}, "tables": {"cells": [cell]}});
    let raise = json!({"type": "hr.salary_change", "org": org, "date": "2026-11-30",
        "header": {"effectiveDate": "2026-12-01", "basis": "Рішення власника"},
        "tables": {"rows": [{"employee": bad, "newSalary": "33000"}]}});
    // The two orders post while the card reads, and are left as drafts.
    let orders = [sheet, raise].map(|doc| {
        let id = json!({"id": t.save_doc(doc, true)["id"]});
        let _ = t.ok("doc.unpost", id.clone());
        id
    });
    let calls = [
        ("hr.vacationRights.get", of.clone()),
        ("hr.personalCard.get", of),
        ("hr.staffing.get", on.clone()),
        ("report.run", report("hr.staffing", &on)),
        ("report.run", report("hr.employees_list", &on)),
        ("report.run", report("hr.contract_control", &on)),
        ("report.run", report("hr.turnover", &range)),
        ("report.run", report("hr.pfu_labour_records", &range)),
    ];
    for (method, params) in &calls {
        let read = t.call(method, params.clone());
        assert!(read.is_ok(), "{method} {params}: {read:?}");
    }
    unguarded(|| {
        t.conn.execute(
            "UPDATE pri_core_catalog_items SET data = json_set(data, '$.workRate', 'ціла') WHERE id = ?1",
            [bad.to_string()],
        )
    })
    .expect("the card of the base");
    for (method, params) in calls {
        let read = t.call(method, params.clone());
        assert!(
            read.is_err(),
            "{method} {params} left the card out: {read:?}"
        );
    }
    for order in orders {
        let posted = t.call("doc.post", order);
        assert!(posted.is_err(), "posted without the card: {posted:?}");
    }
}

/// The traveller's card does not read: the pay by the average is not left blank — a trip without
/// the pay would post.
#[test]
fn a_card_that_does_not_read_is_the_error_of_the_trip_not_a_blank_pay() {
    let mut t = app_on("2026-07-01");
    let org = t.org("ТОВ «Відрядження»");
    let bad = veteran(&mut t, org, "Кравчук Олег Романович", "30000");
    let trip = json!({"doc": {"type": "hr.business_trip", "org": org, "date": "2026-07-01",
        "header": {"tripKind": "DOMESTIC", "destination": "Україна, м. Одеса", "purpose": "Монтаж"},
        "tables": {"travellers": [{"employee": bad, "from": "2026-07-06", "to": "2026-07-08"}]}}});
    // A card that reads: three working days are planned.
    let read = t.ok("doc.recalculate", trip.clone());
    assert_eq!(read["tables"]["travellers"][0]["workingDays"], json!(3));
    unguarded(|| {
        t.conn.execute(
            "UPDATE pri_core_catalog_items SET data = json_set(data, '$.workRate', 'ціла') WHERE id = ?1",
            [bad.to_string()],
        )
    })
    .expect("the card of the base");
    let read = t.call("doc.recalculate", trip);
    assert!(read.is_err(), "the pay of the traveller is blank: {read:?}");
}

/// The record of a hire in the staff register is no structure: without it the person would not be
/// employed, and the lists, the rights and the payroll would leave the person out.
#[test]
fn a_damaged_record_of_the_staff_register_is_an_error_not_a_person_who_is_not_employed() {
    let mut t = app_on("2026-11-30");
    let org = t.org("ТОВ «Пошкоджений запис»");
    let emp = employee(
        &mut t,
        org,
        "Гнатюк Лариса Петрівна",
        "30000",
        json!({"hireDate": null}),
    );
    let _ = post_hr(
        &mut t,
        "hr.hire",
        org,
        "2026-11-02",
        json!({"employee": emp, "startDate": "2026-11-02", "salary": "30000", "workRate": "1"}),
    );
    let on = json!({"org": org, "date": "2026-11-30"});
    let calls = [
        (
            "hr.vacationRights.get",
            json!({"org": org, "employee": emp, "date": "2026-11-30"}),
        ),
        ("hr.staffing.get", on.clone()),
        (
            "report.run",
            json!({"code": "hr.employees_list", "params": on}),
        ),
        ("payroll.preview", json!({"org": org, "period": "2026-11"})),
    ];
    for (method, params) in &calls {
        let read = t.call(method, params.clone());
        assert!(read.is_ok(), "{method}: {read:?}");
    }
    let damaged = unguarded(|| {
        t.conn.execute(
            "UPDATE pri_core_info_records SET value = '[]' WHERE register = 'payroll.hr'",
            [],
        )
    })
    .expect("the records of the base");
    assert_eq!(damaged, 1, "the record of the hire");
    for (method, params) in calls {
        let read = t.call(method, params);
        assert!(read.is_err(), "{method} left the person out: {read:?}");
    }
}
