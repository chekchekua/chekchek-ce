//! The classifier of professions of the reference data pack (`payroll.professions`) and a pack
//! made before that set existed: the program works as it did without the classifier, and the set
//! that comes later does not touch the accountant's own cards.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::reference::PackStore;
use module_sdk_ledger::testing::sql::Connection;
use pretty_assertions::assert_eq;

use super::common::builder_on;

const SET: &str = "payroll.professions";

/// The application and a database it made with the pack that has no classifier of professions.
fn base_with_old_pack() -> (App, Connection) {
    let app = builder_on("2026-12-25").try_build().unwrap();
    app.set_reference_packs(PackStore::test_without(&[SET]).unwrap());
    let conn = app.open_in_memory().unwrap();
    (app, conn)
}

fn ok(app: &App, conn: &mut Connection, method: &str, params: Value) -> Value {
    match app.call(conn, method, params) {
        Ok((v, _)) => v,
        Err(e) => panic!("{method}: {e}"),
    }
}

/// The first user of the base, its administrator: a card «Система» creates counts as the program's.
fn accountant(app: &App, conn: &mut Connection) -> Actor {
    const NAME: &str = "Олена Бухгалтер";
    let user = ok(
        app,
        conn,
        "user.create",
        json!({"name": NAME, "password": "секрет-1"}),
    );
    Actor::user(user["id"].as_str().unwrap().parse().unwrap(), NAME)
}

/// Saves the card of a profession as `actor` and returns it.
fn profession(app: &App, conn: &mut Connection, actor: &Actor, item: Value) -> Value {
    let params = json!({"type": "hr.profession", "item": item});
    app.call_as(conn, actor, "catalog.save", params).unwrap().0
}

fn professions(app: &App, conn: &mut Connection, search: &str) -> Vec<Value> {
    let list = ok(
        app,
        conn,
        "catalog.list",
        json!({"type": "hr.profession", "search": search}),
    );
    list["items"].as_array().unwrap().clone()
}

/// The organization of the base (the signals are those of an organization).
fn organization(app: &App, conn: &mut Connection) -> Value {
    let list = ok(app, conn, "catalog.list", json!({"type": "organization"}));
    if let Some(org) = list["items"].as_array().unwrap().first() {
        return org["id"].clone();
    }
    let data = json!({"kind": "LEGAL", "edrpou": "12345678", "vatPayer": false});
    let item = json!({"name": "ТОВ «Приклад»", "data": data});
    ok(
        app,
        conn,
        "catalog.save",
        json!({"type": "organization", "item": item}),
    )["id"]
        .clone()
}

/// The text of the signal «Довідкові дані не завантажено».
fn missing_data(app: &App, conn: &mut Connection) -> String {
    let org = organization(app, conn);
    let list = ok(
        app,
        conn,
        "review.signal.list",
        json!({"org": org, "section": "main"}),
    );
    let signals = list["signals"].as_array().unwrap();
    signals
        .iter()
        .find(|s| s["code"] == "engine.reference_data_missing")
        .map(|s| s["text"].as_str().unwrap().to_string())
        .unwrap_or_default()
}

#[test]
fn a_pack_without_the_classifier_leaves_the_professions_to_the_accountant() {
    let (app, mut conn) = base_with_old_pack();
    // Not an error: the pack is applied, and the demo companies do not need the classifier.
    assert!(app.is_current(&conn).unwrap());
    assert_eq!(app.demo_data_refusal(), None);
    // The catalog is empty, and «Потребує уваги» names what is not loaded.
    assert_eq!(professions(&app, &mut conn, ""), Vec::<Value>::new());
    let text = missing_data(&app, &mut conn);
    assert!(text.contains("Класифікатор професій"), "{text}");
    // The code of a position is typed by hand, and the accountant adds a profession.
    let typed = ok(
        &app,
        &mut conn,
        "catalog.save",
        json!({"type": "position", "item": {"name": "Ревізор", "data": {"classifierCode": "2411.2"}}}),
    );
    assert_eq!(typed["data"]["classifierCode"], "2411.2");
    let user = accountant(&app, &mut conn);
    let own = profession(
        &app,
        &mut conn,
        &user,
        json!({"name": "Бухгалтер-ревізор", "data": {"kpCode": "2411.2"}}),
    );
    let position = ok(
        &app,
        &mut conn,
        "catalog.save",
        json!({"type": "position", "item": {"name": "Старший ревізор", "data": {"profession": own["id"]}}}),
    );
    assert_eq!(position["data"]["classifierCode"], "2411.2");
}

#[test]
fn the_classifier_that_comes_later_keeps_the_cards_of_the_accountant() {
    let (app, mut conn) = base_with_old_pack();
    let user = accountant(&app, &mut conn);
    let own = profession(
        &app,
        &mut conn,
        &user,
        json!({"name": "Бухгалтер-ревізор", "data": {"kpCode": "2411.2"}}),
    );
    app.set_reference_packs(PackStore::test());
    let report = ok(&app, &mut conn, "referenceData.apply", json!({}));
    let set = report["sets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["code"] == SET)
        .unwrap();
    // The 11 titles of the test pack; the card of the accountant is not one of them.
    assert_eq!(set["added"], 11, "{report:#}");
    assert!(!missing_data(&app, &mut conn).contains("Класифікатор професій"));
    // The card of the accountant is still there with its id, next to that of the pack, and can be
    // edited although the pack has the same title.
    let same = professions(&app, &mut conn, "Бухгалтер-ревізор");
    assert_eq!(same.len(), 2, "{same:#?}");
    assert!(same.iter().any(|p| p["id"] == own["id"]));
    let edited = profession(
        &app,
        &mut conn,
        &user,
        json!({"id": own["id"], "name": "Бухгалтер-ревізор", "data": {"kpCode": "2411.2", "edition": "Зміна № 17"}}),
    );
    assert_eq!(edited["data"]["edition"], "Зміна № 17");
    // A second own card with that title is refused.
    let Err(e) = app.call(
        &mut conn,
        "catalog.save",
        json!({"type": "hr.profession", "item": {"name": "Бухгалтер-ревізор", "data": {"kpCode": "2411.2"}}}),
    ) else {
        panic!("the second card is saved");
    };
    assert!(e.to_string().contains("уже є в класифікаторі"), "{e}");
}
