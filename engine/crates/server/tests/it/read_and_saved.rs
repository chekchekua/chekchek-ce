//! A client sends back the document it read: whatever an answer adds to the document (the state of
//! the form, the warnings, what changed on the cards of its parties) is a known key of `doc.save`,
//! and saving it unchanged changes nothing in it.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::build_app;

/// The demo year that has the documents.
const YEAR: i32 = 2026;

struct Base {
    app: engine::App,
    conn: rusqlite::Connection,
    org: Value,
}

impl Base {
    fn demo() -> Base {
        let app = build_app(Some(":memory:")).expect("app");
        let conn = app.open_in_memory().expect("db");
        let mut base = Base {
            app,
            conn,
            org: Value::Null,
        };
        base.org =
            base.ok("demo.seed", json!({"template": "demo_trade", "year": YEAR}))["org"].clone();
        base
    }

    /// One call as a client makes it: the envelope, the check of the params, the use case.
    fn call(&mut self, method: &str, params: Value) -> Result<Value, Value> {
        let request = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let response = self
            .app
            .handle_value(&mut self.conn, request)
            .response
            .expect("a response");
        match response.get("error") {
            Some(e) => Err(e.clone()),
            None => Ok(response["result"].clone()),
        }
    }

    #[track_caller]
    fn ok(&mut self, method: &str, params: Value) -> Value {
        self.call(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e:#}"))
    }

    /// Renames every party of the demo base, so the documents already posted print a name their
    /// cards no longer have.
    fn rename_the_parties(&mut self) {
        let mut cards = vec![("organization", self.org.clone())];
        let parties = self.ok(
            "catalog.list",
            json!({"type": "counterparty", "limit": 1000}),
        );
        for item in parties["items"].as_array().expect("the counterparties") {
            if item["isGroup"] != true {
                cards.push(("counterparty", item["id"].clone()));
            }
        }
        for (kind, id) in cards {
            let mut item = self.ok("catalog.get", json!({"type": kind, "id": id}));
            let name = item["name"].as_str().expect("a name").to_string();
            item["name"] = json!(format!("{name} (нова назва)"));
            // The counterparties of the program itself keep their names.
            let _ = self.call("catalog.save", json!({"type": kind, "item": item}));
        }
    }

    /// A document of every type: the stored one that tells most about its form, else a new draft.
    fn document_of_every_type(&mut self) -> BTreeMap<String, Value> {
        let org = self.org.clone();
        let list = self.ok("doc.list", json!({"org": org, "limit": 5000}));
        let mut found: BTreeMap<String, Value> = BTreeMap::new();
        for row in list["items"].as_array().expect("the documents") {
            let code = row["type"].as_str().expect("a type");
            let told = |doc: &Value| doc.get("changedRequisites").is_some();
            if found.get(code).is_some_and(told) {
                continue;
            }
            let doc = self.ok("doc.get", json!({"id": row["id"]}));
            if !found.contains_key(code) || told(&doc) {
                found.insert(code.to_string(), doc);
            }
        }
        let types = self.ok("meta.documentTypes", json!({}));
        for meta in types.as_array().expect("the types") {
            let code = meta["code"].as_str().expect("a code");
            if found.contains_key(code) {
                continue;
            }
            // A type made only from another document has no blank draft.
            if let Ok(draft) = self.call("doc.new", json!({"type": code, "org": org})) {
                found.insert(code.to_string(), draft);
            }
        }
        found
    }
}

/// The types whose tables the program itself fills when a new draft is saved for the first time (a
/// report calculated from the books): what comes back unchanged is the draft saved once.
const FILLED_ON_FIRST_SAVE: &[&str] = &["excise.turnover_report"];

/// The messages of `error` about a key the program does not know.
fn unknown_fields(error: &Value) -> Vec<String> {
    error["data"]["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["code"] == "UNKNOWN_FIELD")
        .map(|m| m["message"].to_string())
        .collect()
}

#[test]
fn a_document_read_and_saved_unchanged_is_taken_and_stays_the_same() {
    let mut base = Base::demo();
    base.rename_the_parties();
    let mut documents = base.document_of_every_type();
    for code in FILLED_ON_FIRST_SAVE {
        let draft = documents.get_mut(*code).expect("a draft of the report");
        *draft = base.ok("doc.save", json!({"doc": draft}));
    }

    let mut problems = Vec::new();
    let mut told = BTreeSet::new();
    let mut saved = 0_usize;
    for (code, read) in &documents {
        if read.get("changedRequisites").is_some() {
            told.insert(code.clone());
        }
        match base.call("doc.save", json!({"doc": read})) {
            Ok(after) => {
                saved += 1;
                for part in ["date", "basedOn", "comment", "header", "tables", "totals"] {
                    if read["id"].is_string() && after[part] != read[part] {
                        problems.push(format!("{code}: {part} {} → {}", read[part], after[part]));
                    }
                }
            }
            // A blank draft, a closed month or a type the program fills itself is refused for its
            // own reason; a key of the program's own answer never is.
            Err(e) => {
                for message in unknown_fields(&e) {
                    problems.push(format!("{code}: {message}"));
                }
            }
        }
    }

    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(saved > 10, "only {saved} documents of {}", documents.len());
    assert!(
        told.len() > 3,
        "the demo year has no documents whose parties changed since: {told:?}"
    );
}
