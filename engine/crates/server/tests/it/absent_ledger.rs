//! The mode «модуль відсутній» for a regulated module: a database seeded by the full build opens
//! in a build without one of its ledger modules (`Composition::without`). The documents of the
//! module are read-only, their rows stay in the books and in the reports of the core, posting,
//! unposting and reclosing name the module and its version, and the full build gets everything
//! back as it was.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};
use server::app_mode::open_state;
use server::paths::Layout;
use server::{Composition, OriginPolicy};
use sha2::{Digest, Sha256};

use super::app_client::{ADMIN_PASSWORD, Client, FIRST_USER, PASSWORD, rpc};

const PORT: u16 = 17394;

/// The last closed month of the seeded database.
const LAST_CLOSED: &str = "2026-03";

fn data_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("oblik-absent-ledger-")
        .tempdir()
        .expect("temporary data directory")
}

fn full() -> Composition {
    Composition::of(&edition_community::EDITION)
}

/// The app mode over `dir` with the build of `composition`.
fn start(dir: &Path, composition: Composition) -> Client {
    Client::new(
        open_state(
            composition.build_app(None).expect("the build"),
            Layout::new(dir),
            None,
            OriginPolicy::own_origin(PORT),
            PORT,
        )
        .expect("app mode state"),
    )
}

async fn ok(client: &Client, method: &str, params: Value) -> Value {
    let v = rpc(client, method, params).await;
    assert!(
        v.get("error").is_none(),
        "{method}: unexpected error: {v:#}"
    );
    v["result"].clone()
}

/// What a path found wrong: the whole path is walked, and the test fails with all of it.
#[derive(Default)]
struct Findings(Vec<String>);

impl Findings {
    fn same<T: PartialEq + std::fmt::Debug>(&mut self, what: &str, now: &T, expected: &T) {
        if now != expected {
            self.0
                .push(format!("{what}: {now:#?}\n  instead of {expected:#?}"));
        }
    }

    /// `text` names the module and its version: the build's, which seeded the database.
    fn names(&mut self, what: &str, text: &str, label: &str) {
        let module = format!("«{label}» версії {}", engine::App::release());
        if !text.contains(&module) {
            self.0
                .push(format!("{what} does not name {module}: «{text}»"));
        }
    }

    /// The call is a business refusal (1006) that names the module.
    async fn refused(&mut self, client: &Client, method: &str, params: Value, label: &str) {
        let v = rpc(client, method, params).await;
        if v["error"]["code"] != 1006 {
            self.0.push(format!("{method} is not refused: {v:#}"));
            return;
        }
        self.names(method, &v["error"]["message"].to_string(), label);
    }

    #[track_caller]
    fn none(self) {
        assert!(self.0.is_empty(), "{}", self.0.join("\n\n"));
    }
}

/// What the accountant entered and the books: a digest of the rows of every table of these tiers.
/// The tables of the journal of changes grow with every login, and a login is written on the card
/// of the user: they are left out.
fn books(file: &Path) -> BTreeMap<String, (usize, String)> {
    let db = rusqlite::Connection::open(file).unwrap();
    let tables: Vec<String> = db
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table'
                AND (name LIKE 'pri\\_%' ESCAPE '\\' OR name LIKE 'led\\_%' ESCAPE '\\')
                AND name NOT LIKE 'pri\\_core\\_audit\\_%' ESCAPE '\\'
                AND name <> 'pri_core_users'
              ORDER BY name",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let mut out = BTreeMap::new();
    for table in tables {
        let mut stmt = db.prepare(&format!("SELECT * FROM {table}")).unwrap();
        let columns = stmt.column_count();
        let mut rows: Vec<String> = stmt
            .query_map([], |r| {
                (0..columns)
                    .map(|i| r.get_ref(i).map(|v| format!("{v:?}")))
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map(|v| v.join("|"))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        rows.sort_unstable();
        let digest = hex::encode(Sha256::digest(rows.join("\n")));
        out.insert(table, (rows.len(), digest));
    }
    out
}

/// The tables that differ, with their numbers of rows: the message of a failed comparison.
fn differing(
    before: &BTreeMap<String, (usize, String)>,
    after: &BTreeMap<String, (usize, String)>,
) -> Vec<String> {
    let names: std::collections::BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    names
        .into_iter()
        .filter(|n| before.get(*n) != after.get(*n))
        .map(|n| {
            format!(
                "{n}: {:?} → {:?}",
                before.get(n).map(|t| t.0),
                after.get(n).map(|t| t.0)
            )
        })
        .collect()
}

async fn trial_balance(client: &Client, org: &Value) -> Value {
    let v = ok(
        client,
        "report.run",
        json!({"code": "trial_balance", "params": {"org": org, "from": "2026-01-01", "to": "2026-03-31"}}),
    )
    .await;
    json!({"rows": v["rows"], "totals": v["totals"]})
}

async fn month_statuses(client: &Client, org: &Value) -> Vec<String> {
    ok(
        client,
        "closing.month.list",
        json!({"org": org, "year": 2026}),
    )
    .await["months"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| format!("{} {} {}", m["period"], m["status"], m["note"]["text"]))
        .collect()
}

/// A database of the IT company closed up to [`LAST_CLOSED`], made by the full build.
async fn seeded(dir: &Path) -> String {
    let client = start(dir, full());
    let created = ok(
        &client,
        "infobase.create",
        json!({"serverPassword": ADMIN_PASSWORD, "name": "Повна складка",
               "template": "demo_it_diia", "through": LAST_CLOSED,
               "firstUser": {"name": FIRST_USER, "password": PASSWORD}}),
    )
    .await;
    created["id"].as_str().unwrap().to_string()
}

async fn organization(client: &Client) -> Value {
    ok(client, "catalog.list", json!({"type": "organization"})).await["items"][0]["id"].clone()
}

/// The first posted document of the module `space` in the journal.
async fn document_of(client: &Client, space: &str) -> Value {
    let all = ok(client, "doc.list", json!({"limit": 500})).await;
    all["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| {
            d["status"] == "POSTED"
                && d["type"]
                    .as_str()
                    .is_some_and(|t| t.split_once('.').is_some_and(|(s, _)| s == space))
        })
        .unwrap_or_else(|| panic!("no document of `{space}`"))
        .clone()
}

/// The whole path for the module `code` named `label`.
async fn without_and_back(code: &str, label: &str) {
    let mut found = Findings::default();
    let dir = data_dir();
    let id = seeded(dir.path()).await;
    let file = Layout::new(dir.path()).base_file(&id);

    let client = start(dir.path(), full());
    client.enter(&id).await;
    let org = organization(&client).await;
    let doc = document_of(&client, code).await["id"].clone();
    let movements = ok(&client, "doc.movements.get", json!({"id": doc})).await;
    let balance = trial_balance(&client, &org).await;
    let statuses = month_statuses(&client, &org).await;
    let total = ok(&client, "doc.list", json!({"limit": 1})).await["total"].clone();
    drop(client);
    let before = books(&file);

    // Without the module.
    let client = start(dir.path(), full().without(&[code]));
    client.enter(&id).await;
    let info = ok(&client, "system.info.get", json!({})).await;
    let absent = info["absentModules"].as_array().unwrap();
    let named = absent
        .iter()
        .find(|m| m["code"] == code)
        .unwrap_or_else(|| panic!("{info:#}"));
    found.same("the label", &named["label"], &json!(label));
    found.names("system.info.get", &named["notice"].to_string(), label);

    // The document is read as stored, with its rows, and is not changed.
    let read = ok(&client, "doc.get", json!({"id": doc})).await;
    found.names(
        "doc.get",
        &read["warnings"][0]["message"].to_string(),
        label,
    );
    let kept = ok(&client, "doc.movements.get", json!({"id": doc})).await;
    found.same(
        "the entries of the document",
        &kept["entries"],
        &movements["entries"],
    );
    for (method, params) in [
        ("doc.post", json!({"id": doc})),
        ("doc.unpost", json!({"id": doc})),
        ("doc.markDeleted", json!({"id": doc, "mark": true})),
        // A month with the rows of the module is neither closed again nor reopened.
        (
            "closing.month.close",
            json!({"org": org, "period": LAST_CLOSED}),
        ),
        (
            "closing.month.reopen",
            json!({"org": org, "period": LAST_CLOSED, "reason": "Перевірка"}),
        ),
    ] {
        found.refused(&client, method, params, label).await;
    }

    // The books and the reports of the core are the same, and the closed months stay closed.
    let now = ok(&client, "doc.list", json!({"limit": 1})).await["total"].clone();
    found.same("the documents without the module", &now, &total);
    let now = trial_balance(&client, &org).await;
    found.same("the balance without the module", &now, &balance);
    let now = month_statuses(&client, &org).await;
    found.same("the months without the module", &now, &statuses);

    // «Потребує уваги» on «Головне» names the module.
    let signals = ok(
        &client,
        "review.signal.list",
        json!({"org": org, "section": "main", "period": LAST_CLOSED,
               "signals": ["engine.modules_absent"]}),
    )
    .await;
    found.names("the signal", &signals.to_string(), label);
    drop(client);
    let without = books(&file);
    found.same(
        "the tables the build without the module changed",
        &differing(&before, &without),
        &Vec::new(),
    );

    // With the module again everything is as it was, and the month is reopened and closed.
    let client = start(dir.path(), full());
    client.enter(&id).await;
    let info = ok(&client, "system.info.get", json!({})).await;
    found.same("no module is absent", &info["absentModules"], &json!([]));
    let now = trial_balance(&client, &org).await;
    found.same("the balance with the module again", &now, &balance);
    let now = month_statuses(&client, &org).await;
    found.same("the months with the module again", &now, &statuses);
    found.same(
        "the tables after the return to the full build",
        &differing(&before, &books(&file)),
        &Vec::new(),
    );
    let read = ok(&client, "doc.get", json!({"id": doc})).await;
    let warned = read["warnings"].to_string().contains("не підключено");
    found.same("the document is still read-only", &warned, &false);
    for (method, params) in [
        (
            "closing.month.reopen",
            json!({"org": org, "period": LAST_CLOSED, "reason": "Перевірка"}),
        ),
        (
            "closing.month.close",
            json!({"org": org, "period": LAST_CLOSED}),
        ),
    ] {
        let v = rpc(&client, method, params).await;
        found.same(method, &v["error"], &Value::Null);
    }
    let now = trial_balance(&client, &org).await;
    found.same("the balance after the closing", &now, &balance);
    found.none();
}

#[tokio::test]
async fn a_base_opens_without_the_payroll_and_gets_everything_back() {
    without_and_back("payroll", "Зарплата і кадри").await;
}

#[tokio::test]
async fn a_base_opens_without_the_sales_and_purchases_and_gets_everything_back() {
    without_and_back("trade", "Продаж і закупівля").await;
}

#[tokio::test]
async fn a_base_opens_without_the_assets_and_gets_everything_back() {
    without_and_back("assets", "Необоротні активи").await;
}

/// Saving in the build without the module what the core keeps with the fields of the module (the
/// card of the organization, the accounting policy) loses none of them.
#[tokio::test]
async fn a_save_without_the_payroll_keeps_its_fields_and_policy() {
    let dir = data_dir();
    let id = seeded(dir.path()).await;

    let client = start(dir.path(), full());
    client.enter(&id).await;
    let org = organization(&client).await;
    let card = json!({"type": "organization", "id": org});
    let policy = json!({"org": org, "date": "2026-04-01"});
    let full_card = ok(&client, "catalog.get", card.clone()).await;
    let mut edition = ok(&client, "policy.get", policy.clone()).await;
    edition["hr"]["tabNumberAuto"] = json!(false);
    ok(
        &client,
        "policy.set",
        json!({"org": org, "validFrom": "2026-04-01", "policy": edition}),
    )
    .await;
    let full_policy = ok(&client, "policy.get", policy.clone()).await;
    assert_eq!(full_policy["hr"]["tabNumberAuto"], false, "{full_policy:#}");
    drop(client);
    let mut found = Findings::default();

    let client = start(dir.path(), full().without(&["payroll"]));
    client.enter(&id).await;
    let read = ok(&client, "catalog.get", card.clone()).await;
    let saved = rpc(
        &client,
        "catalog.save",
        json!({"type": "organization",
               "item": {"id": org, "version": read["version"], "name": "ТОВ «Нова назва»",
                        "data": read["data"]}}),
    )
    .await;
    found.same("catalog.save", &saved["error"], &Value::Null);
    let mut edition = ok(&client, "policy.get", policy.clone()).await;
    found.same(
        "the section of the module in the form",
        &edition["hr"],
        &Value::Null,
    );
    let negative = json!(full_policy["allowNegativeStock"] != json!(true));
    edition["allowNegativeStock"] = negative.clone();
    let saved = rpc(
        &client,
        "policy.set",
        json!({"org": org, "validFrom": "2026-04-01", "policy": edition}),
    )
    .await;
    found.same("policy.set", &saved["error"], &Value::Null);
    // A month without rows of the module is closed as usual.
    let closed = rpc(
        &client,
        "closing.month.close",
        json!({"org": org, "period": "2026-04"}),
    )
    .await;
    found.same("closing.month.close", &closed["error"], &Value::Null);
    drop(client);

    let client = start(dir.path(), full());
    client.enter(&id).await;
    let back = ok(&client, "catalog.get", card).await;
    found.same("the name", &back["name"], &json!("ТОВ «Нова назва»"));
    found.same("the card", &back["data"], &full_card["data"]);
    let back = ok(&client, "policy.get", policy).await;
    found.same("the policy", &back["hr"], &full_policy["hr"]);
    found.same("the edition", &back["allowNegativeStock"], &negative);
    found.none();
}
