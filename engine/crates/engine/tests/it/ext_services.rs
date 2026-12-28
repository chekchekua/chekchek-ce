//! External services (`engine::ext`): who registers them, what they may declare, how the values of
//! their fields are checked and kept, and that the books never see them.

use engine::Actor;
use engine::ext::service::WebhookChange;
use engine::prelude::*;
use engine::testing::{FnDocument, TestApp, amount};
use pretty_assertions::assert_eq;

/// `test_deal`: a counterparty and an amount → Dt 361 Ct 702. The posting is deliberately greedy:
/// the content of its entry names every key of the header and of the rows it can see, so a value
/// of a service would get into the books if a posting could read it.
fn app() -> TestApp {
    TestApp::builder()
        .configure(|app| {
            app.document(FnDocument::new(
                DocumentTypeMeta::new("test_deal", "Тестова угода", "Тестові угоди", "test")
                    .field(
                        FieldMeta::reference("counterparty", "Контрагент", "counterparty")
                            .party(engine::meta::PartyMeta::default().settles())
                            .required(),
                    )
                    .field(FieldMeta::amount("amount", "Сума").required())
                    .table(TableMeta::new(
                        "lines",
                        "Рядки",
                        vec![FieldMeta::qty("qty", "Кількість").required()],
                    )),
                |_, doc| {
                    let mut seen: Vec<String> = doc.header.keys().cloned().collect();
                    for row in doc.rows("lines") {
                        seen.extend(row.keys().cloned());
                    }
                    let cp = doc.header.req_id("counterparty", "Контрагент")?;
                    let mut set = MovementSet::new();
                    set.entry(
                        GlEntry::new("361", "702", doc.header.get_amount("amount")?)
                            .dr_subs([cp])
                            .content(seen.join(" ")),
                    );
                    Ok(set)
                },
            ))
            // In a section, so the roles of the books read and post it.
            .place("sales", 10);
        })
        .build()
}

fn crm_fields() -> Value {
    json!({
        "fields": [
            {"code": "dealId", "label": "Номер угоди", "kind": {"type": "STRING"}},
            {"code": "probability", "label": "Імовірність, %", "kind": {"type": "INT"}},
            {"code": "budget", "label": "Бюджет", "kind": {"type": "AMOUNT"}},
            {"code": "manager", "label": "Менеджер", "kind": {"type": "REF", "catalog": "person"}},
            {"code": "stage", "label": "Етап", "table": "lines", "kind": {"type": "ENUM", "values": [
                {"code": "WON", "label": "Виграно"}, {"code": "LOST", "label": "Програно"}]}},
        ],
        "actions": [{"code": "refresh", "label": "Оновити з CRM"}],
    })
}

/// Registers the service `code`; the answer of `ext.service.create`.
fn register(t: &mut TestApp, admin: &Actor, code: &str, name: &str) -> Value {
    t.call_as(
        admin,
        "ext.service.create",
        json!({"code": code, "name": name, "contract": "1.0"}),
    )
    .unwrap_or_else(|e| panic!("{}: {}", e.message, e.data))
}

/// A user of the role «Бухгалтер»: everything of the books, not the right «Користувачі й ролі».
fn accountant(t: &mut TestApp, name: &str) -> Actor {
    let u = t.ok(
        "user.create",
        json!({"name": name, "password": "пароль-тесту", "roles": ["accountant"]}),
    );
    Actor::user(Id::parse(u["id"].as_str().unwrap()).unwrap(), name)
}

fn actor_of(t: &TestApp, issued: &Value) -> Actor {
    let token = issued["token"].as_str().unwrap().to_string();
    t.read(|ctx| ctx.agent_actor(&token, "test"))
}

struct Crm {
    t: TestApp,
    admin: Actor,
    crm: Actor,
    org: Id,
    cp: Id,
}

/// A database with the service `crm` that declared its fields for `test_deal`.
fn with_crm() -> Crm {
    let mut t = app();
    let admin = t.user("Анна Коваль");
    let issued = register(&mut t, &admin, "crm", "CRM «Зв'язок»");
    let crm = actor_of(&t, &issued);
    let done = t
        .call_as(
            &crm,
            "ext.define",
            json!({"targetKind": "DOCUMENT", "target": "test_deal", "definition": crm_fields()}),
        )
        .unwrap_or_else(|e| panic!("{}: {}", e.message, e.data));
    assert_eq!(done["service"], "crm");
    assert_eq!(done["version"], 1);
    let org = t.org("ТОВ «Альфа»");
    let cp = t.counterparty("ТОВ «Покупець»");
    Crm {
        t,
        admin,
        crm,
        org,
        cp,
    }
}

impl Crm {
    fn deal(&self, header: Value, rows: Value) -> Value {
        let mut h = json!({"counterparty": self.cp, "amount": "1200"});
        for (k, v) in header.as_object().unwrap() {
            h[k] = v.clone();
        }
        self.t.doc_json(
            "test_deal",
            self.org,
            "2026-03-10",
            h,
            json!({"lines": rows}),
        )
    }

    fn save(&mut self, doc: Value, post: bool) -> Value {
        self.t.ok("doc.save", json!({"doc": doc, "post": post}))
    }

    /// The fields of the errors of a refused save.
    fn refused(&mut self, doc: Value) -> Vec<(String, String)> {
        let e = self.t.err("doc.save", json!({"doc": doc}));
        assert_eq!(e.code, 1001, "{}", e.message);
        e.data["errors"]
            .as_array()
            .or_else(|| e.data["messages"].as_array())
            .unwrap_or_else(|| panic!("{}", e.data))
            .iter()
            .map(|m| {
                (
                    m["field"].as_str().unwrap_or_default().to_string(),
                    m["message"].as_str().unwrap_or_default().to_string(),
                )
            })
            .collect()
    }
}

// ---- registration ----

#[test]
fn only_an_administrator_registers_a_service() {
    let mut t = app();
    let admin = t.user("Анна Коваль");
    let other = accountant(&mut t, "Петро Гриценко");
    let params = json!({"code": "crm", "name": "CRM", "contract": "1.0"});

    let refused = t
        .call_as(&other, "ext.service.create", params.clone())
        .unwrap_err();
    assert_eq!(refused.code, 1007, "{}", refused.message);
    // Nor by an AI agent of the administrator, whatever the rights of that person.
    let token = t
        .call_as(&admin, "user.agentToken.create", json!({"access": "WRITE"}))
        .unwrap();
    let agent = actor_of(&t, &token);
    assert_eq!(
        t.call_as(&agent, "ext.service.create", params.clone())
            .unwrap_err()
            .code,
        1007
    );
    // Nor by another service.
    let issued = t.call_as(&admin, "ext.service.create", params).unwrap();
    let crm = actor_of(&t, &issued);
    let from_service = json!({"code": "bi", "name": "BI", "contract": "1.0"});
    for (method, params) in [
        ("ext.service.create", from_service),
        ("ext.serviceToken.create", json!({"service": "crm"})),
        ("user.create", json!({"name": "Хтось"})),
        ("user.agentToken.create", json!({"access": "WRITE"})),
    ] {
        assert_eq!(
            t.call_as(&crm, method, params).unwrap_err().code,
            1007,
            "{method}"
        );
    }
    let services = t.call_as(&admin, "ext.service.list", json!({})).unwrap();
    assert_eq!(services["items"].as_array().unwrap().len(), 1);
    assert_eq!(services["items"][0]["user"]["kind"], "SERVICE");
}

#[test]
fn a_registration_checks_the_code_the_name_and_the_contract() {
    let mut t = app();
    let admin = t.user("Анна Коваль");
    register(&mut t, &admin, "crm", "CRM");
    for (params, field) in [
        (
            json!({"code": "CRM-1", "name": "Інший", "contract": "1.0"}),
            "code",
        ),
        (
            json!({"code": "crm", "name": "Інший", "contract": "1.0"}),
            "code",
        ),
        (
            json!({"code": "bi", "name": "crm", "contract": "1.0"}),
            "name",
        ),
        (
            json!({"code": "bi", "name": "Анна  Коваль", "contract": "1.0"}),
            "name",
        ),
        (
            json!({"code": "bi", "name": "BI", "contract": "9.0"}),
            "contract",
        ),
        (
            json!({"code": "bi", "name": "BI", "contract": "перша"}),
            "contract",
        ),
    ] {
        let e = t
            .call_as(&admin, "ext.service.create", params.clone())
            .unwrap_err();
        assert_eq!(e.code, 1001, "{params}: {}", e.message);
        assert!(
            e.data.to_string().contains(&format!("\"{field}\"")),
            "{}",
            e.data
        );
    }
}

#[test]
fn a_service_has_no_password_and_stops_when_disabled_or_given_a_new_token() {
    let Crm { mut t, admin, .. } = with_crm();
    let services = t.call_as(&admin, "ext.service.list", json!({})).unwrap();
    let user = services["items"][0]["user"]["id"].clone();
    let e = t
        .call_as(
            &admin,
            "user.setPassword",
            json!({"id": user, "password": "пароль-123"}),
        )
        .unwrap_err();
    assert_eq!(e.code, 1006, "{}", e.message);

    // A new token ends the previous one.
    let second = t
        .call_as(&admin, "ext.serviceToken.create", json!({"service": "crm"}))
        .unwrap();
    let live = t
        .call_as(&admin, "user.agentToken.list", json!({"user": user}))
        .unwrap();
    assert_eq!(live["items"].as_array().unwrap().len(), 1);

    // A disabled service is refused at once.
    let token = second["token"].as_str().unwrap().to_string();
    t.read(|ctx| ctx.agent_actor(&token, "test"));
    t.call_as(&admin, "user.disable", json!({"id": user}))
        .unwrap();
    let refused = t.read(|ctx| Ok(ctx.agent_actor(&token, "test").is_err()));
    assert!(refused);
    let defs = t.ok("ext.list", json!({}));
    assert_eq!(defs["items"][0]["active"], false);
}

#[test]
fn the_journal_names_the_service_not_a_person_or_an_agent() {
    let mut c = with_crm();
    let doc = c.deal(json!({"ext.crm.dealId": "17"}), json!([]));
    let crm = c.crm.clone();
    c.t.call_as(&crm, "doc.save", json!({"doc": doc})).unwrap();
    let rows: Vec<(String, String)> = c
        .t
        .conn
        .prepare("SELECT method, actor_kind FROM pri_core_audit_operations WHERE user_name = ?1 ORDER BY id")
        .unwrap()
        .query_map(["CRM «Зв'язок»"], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        rows,
        [
            ("ext.define".to_string(), "SERVICE".to_string()),
            ("doc.save".to_string(), "SERVICE".to_string()),
        ]
    );
}

// ---- declarations ----

#[test]
fn a_service_declares_only_its_own_fields_and_an_agent_none() {
    let Crm {
        mut t, admin, crm, ..
    } = with_crm();
    register(&mut t, &admin, "bi", "BI");
    let params = |service: &str| {
        json!({"service": service, "targetKind": "DOCUMENT", "target": "test_deal",
               "definition": {"fields": []}})
    };
    assert_eq!(
        t.call_as(&crm, "ext.define", params("bi"))
            .unwrap_err()
            .code,
        1007
    );
    let remove = json!({"service": "bi", "targetKind": "DOCUMENT", "target": "test_deal"});
    assert_eq!(
        t.call_as(&crm, "ext.remove", remove).unwrap_err().code,
        1007
    );

    let token = t
        .call_as(&admin, "user.agentToken.create", json!({"access": "WRITE"}))
        .unwrap();
    let agent = actor_of(&t, &token);
    assert_eq!(
        t.call_as(&agent, "ext.define", params("bi"))
            .unwrap_err()
            .code,
        1007
    );
    let other = accountant(&mut t, "Петро Гриценко");
    assert_eq!(
        t.call_as(&other, "ext.define", params("bi"))
            .unwrap_err()
            .code,
        1007
    );
    // A person with the right may; an unregistered service is 1004.
    t.call_as(&admin, "ext.define", params("bi")).unwrap();
    assert_eq!(
        t.call_as(&admin, "ext.define", params("wms"))
            .unwrap_err()
            .code,
        1004
    );
}

#[test]
fn every_error_of_a_declaration_is_reported_at_once() {
    let Crm { mut t, crm, .. } = with_crm();
    let e = t
        .call_as(
            &crm,
            "ext.define",
            json!({"targetKind": "DOCUMENT", "target": "test_deal", "definition": {
                "fields": [
                    {"code": "Deal Id", "label": "Номер", "kind": {"type": "STRING"}},
                    {"code": "a", "label": " ", "kind": {"type": "STRING"}},
                    {"code": "a", "label": "Двічі", "kind": {"type": "STRING"}},
                    {"code": "b", "label": "Б", "kind": {"type": "REF", "catalog": "нема"}},
                    {"code": "c", "label": "В", "kind": {"type": "ENUM", "values": []}},
                    {"code": "d", "label": "Г", "kind": {"type": "STRING"}, "table": "нема"},
                    {"code": "e", "label": "Ґ", "kind": {"type": "STRING"}, "required": true},
                ],
                "actions": [{"code": "x", "label": "Дія"}, {"code": "x", "label": "Дія"}],
            }}),
        )
        .unwrap_err();
    assert_eq!(e.code, 1001);
    let text = e.data.to_string();
    for path in [
        "definition.fields[0].code",
        "definition.fields[1].label",
        "definition.fields[2].code",
        "definition.fields[3].kind.catalog",
        "definition.fields[4].kind.values",
        "definition.fields[5].table",
        "definition.fields[6].required",
        "definition.actions[1].code",
    ] {
        assert!(text.contains(path), "{path}: {text}");
    }
    let unknown = t
        .call_as(
            &crm,
            "ext.define",
            json!({"targetKind": "DOCUMENT", "target": "нема", "definition": {}}),
        )
        .unwrap_err();
    assert_eq!(unknown.code, 1001);
}

#[test]
fn the_same_declaration_again_writes_nothing() {
    let Crm { mut t, crm, .. } = with_crm();
    let define = |t: &mut TestApp, definition: Value| {
        t.call_as(
            &crm,
            "ext.define",
            json!({"targetKind": "DOCUMENT", "target": "test_deal", "definition": definition}),
        )
        .unwrap()["version"]
            .clone()
    };
    assert_eq!(define(&mut t, crm_fields()), 1);
    assert_eq!(define(&mut t, json!({"fields": []})), 2);
}

// ---- values ----

#[test]
fn values_are_checked_normalized_and_shown() {
    let mut c = with_crm();
    let person =
        c.t.catalog("person", "Олена Шевчук", json!({"rnokpp": "2345678901"}));
    let doc = c.deal(
        json!({"ext.crm.dealId": "17", "ext.crm.budget": "1500.5", "ext.crm.manager": person}),
        json!([{"qty": "1", "ext.crm.stage": "WON"}]),
    );
    let saved = c.save(doc, false);
    assert_eq!(saved["header"]["ext.crm.dealId"], "17");
    assert_eq!(saved["header"]["ext.crm.budget"], "1500.50");
    assert_eq!(saved["header"]["ext.crm.manager$"], "Олена Шевчук");
    assert_eq!(saved["tables"]["lines"][0]["ext.crm.stage$"], "Виграно");
    // Saved as read, with the display values, nothing changes.
    let again = c.save(saved.clone(), false);
    assert_eq!(again["header"], saved["header"]);
    assert_eq!(again["tables"], saved["tables"]);
}

#[test]
fn wrong_and_undeclared_values_are_refused_together() {
    let mut c = with_crm();
    let doc = c.deal(
        json!({
            "ext.crm.probability": "багато",
            "ext.crm.manager": Id::new(),
            "ext.crm.colour": "синій",
            "ext.bi.score": "5",
            "ext.": "х",
            "ext.crm.stage": "WON",
        }),
        json!([{"qty": "1", "ext.crm.stage": "MAYBE"}, {"qty": "1", "ext.crm.dealId": "17"}]),
    );
    let fields: Vec<String> = c.refused(doc).into_iter().map(|(f, _)| f).collect();
    for expected in [
        "ext.crm.probability",
        "ext.crm.manager",
        "ext.crm.colour",
        "ext.bi.score",
        "ext.",
        "ext.crm.stage",
        "lines[0].ext.crm.stage",
        "lines[1].ext.crm.dealId",
    ] {
        assert!(
            fields.iter().any(|f| f == expected),
            "{expected}: {fields:?}"
        );
    }
    let doc = c.deal(json!({"ext.crm.dealId": "x".repeat(4_001)}), json!([]));
    assert_eq!(c.refused(doc).len(), 1);
}

#[test]
fn a_caller_that_does_not_name_a_value_keeps_it_and_null_removes_it() {
    let mut c = with_crm();
    let doc = c.deal(json!({"ext.crm.dealId": "17"}), json!([]));
    let mut saved = c.save(doc, false);
    saved["header"]
        .as_object_mut()
        .unwrap()
        .remove("ext.crm.dealId");
    let mut kept = c.save(saved, false);
    assert_eq!(kept["header"]["ext.crm.dealId"], "17");
    kept["header"]["ext.crm.dealId"] = Value::Null;
    let gone = c.save(kept, false);
    assert_eq!(gone["header"].get("ext.crm.dealId"), None);
}

#[test]
fn a_document_keeps_the_values_of_a_removed_declaration_but_takes_no_new_ones() {
    let mut c = with_crm();
    let doc = c.deal(
        json!({"ext.crm.dealId": "17"}),
        json!([{"qty": "1", "ext.crm.stage": "WON"}]),
    );
    let saved = c.save(doc, false);
    let crm = c.crm.clone();
    let remove = json!({"targetKind": "DOCUMENT", "target": "test_deal"});
    c.t.call_as(&crm, "ext.remove", remove.clone()).unwrap();
    assert_eq!(
        c.t.call_as(&crm, "ext.remove", remove).unwrap_err().code,
        1004
    );

    let mut again = c.save(saved, false);
    assert_eq!(again["header"]["ext.crm.dealId"], "17");
    assert_eq!(again["tables"]["lines"][0]["ext.crm.stage"], "WON");
    again["header"]["ext.crm.dealId"] = json!("18");
    assert_eq!(c.refused(again).len(), 1);
}

#[test]
fn a_copy_of_a_document_has_no_values_of_the_services() {
    let mut c = with_crm();
    let doc = c.deal(
        json!({"ext.crm.dealId": "17"}),
        json!([{"qty": "1", "ext.crm.stage": "WON"}]),
    );
    let saved = c.save(doc, false);
    let copy = c.t.ok("doc.copy", json!({"id": saved["id"]}));
    assert!(!copy.to_string().contains("ext.crm"), "{copy}");
}

#[test]
fn a_card_of_a_catalog_has_the_fields_too() {
    let mut c = with_crm();
    let crm = c.crm.clone();
    let define = json!({"targetKind": "CATALOG", "target": "counterparty", "definition": {
        "fields": [{"code": "segment", "label": "Сегмент", "kind": {"type": "ENUM", "values": [
            {"code": "VIP", "label": "Ключовий"}]}}]}});
    c.t.call_as(&crm, "ext.define", define).unwrap();
    let with_action = json!({"targetKind": "CATALOG", "target": "counterparty", "definition": {
        "actions": [{"code": "x", "label": "Дія"}]}});
    assert_eq!(
        c.t.call_as(&crm, "ext.define", with_action)
            .unwrap_err()
            .code,
        1001
    );

    let item = |value: Value| {
        json!({"type": "counterparty", "item": {"name": "ТОВ «Клієнт»",
               "data": {"ext.crm.segment": value}}})
    };
    let saved = c.t.ok("catalog.save", item(json!("VIP")));
    assert_eq!(saved["data"]["ext.crm.segment"], "VIP", "{saved}");
    let read = c.t.ok(
        "catalog.get",
        json!({"type": "counterparty", "id": saved["id"]}),
    );
    assert_eq!(read["data"]["ext.crm.segment$"], "Ключовий", "{read}");
    assert_eq!(c.t.err("catalog.save", item(json!("ІНШЕ"))).code, 1001);
}

// ---- the books ----

#[test]
fn a_posting_never_sees_the_values_of_a_service() {
    let mut c = with_crm();
    let doc = c.deal(
        json!({"ext.crm.dealId": "17"}),
        json!([{"qty": "1", "ext.crm.stage": "WON"}]),
    );
    let posted = c.save(doc, true);
    assert_eq!(posted["status"], "POSTED");
    assert_eq!(posted["header"]["ext.crm.dealId"], "17");
    assert_eq!(posted["tables"]["lines"][0]["ext.crm.stage"], "WON");
    let id = Id::parse(posted["id"].as_str().unwrap()).unwrap();
    let content = c.t.entries(id)[0].entry.content.clone();
    assert!(!content.contains("ext."), "{content}");
    assert_eq!(c.t.net(c.org, "361", "2026-03-31"), amount("1200.00"));

    // The same document without the service gives the same books, whoever reposts it.
    let before = format!("{:?}", c.t.entry_triples(id));
    let crm = c.crm.clone();
    let remove = json!({"targetKind": "DOCUMENT", "target": "test_deal"});
    c.t.call_as(&crm, "ext.remove", remove).unwrap();
    let reposted = c.t.ok("doc.post", json!({"id": id}));
    assert_eq!(reposted["header"]["ext.crm.dealId"], "17");
    assert_eq!(format!("{:?}", c.t.entry_triples(id)), before);
    assert_eq!(c.t.entries(id)[0].entry.content, content);
}

/// The mechanism that keeps a call to a service out of the books: every transaction of a call
/// marks its thread, and the only function of the server that sends a request refuses there.
#[test]
fn no_call_to_a_service_from_a_transaction() {
    let mut t = TestApp::builder()
        .configure(|app| {
            app.document(FnDocument::new(
                DocumentTypeMeta::new("test_caller", "Тест", "Тести", "test"),
                |_, _| {
                    engine::ext::outbound::refuse_inside_transaction()?;
                    Ok(MovementSet::new())
                },
            ));
        })
        .build();
    engine::ext::outbound::refuse_inside_transaction().unwrap();
    let org = t.org("ТОВ «Альфа»");
    let doc = t.doc_json("test_caller", org, "2026-03-10", json!({}), json!({}));
    let e = t.err("doc.save", json!({"doc": doc, "post": true}));
    assert_eq!(e.code, -32603, "{}", e.message);
    engine::ext::outbound::refuse_inside_transaction().unwrap();
}

// ---- the delivery of the events ----

const HOOK: &str = "https://crm.example.com/hook";

/// The first address of the service, with its secret.
const ADDRESS: WebhookChange<'static> = WebhookChange::Address {
    url: HOOK,
    secret: Some("sealed"),
};

fn code() -> engine::ext::service::ServiceCode {
    engine::ext::service::ServiceCode::parse("crm").unwrap()
}

/// `minutes` after the start of the test.
fn at(minutes: i64) -> engine::Stamp {
    engine::Stamp::now().after(chrono::Duration::minutes(minutes))
}

impl Crm {
    fn change_webhook(
        &mut self,
        change: WebhookChange<'_>,
    ) -> engine::Result<engine::ext::service::Service> {
        let admin = self.admin.clone();
        self.t
            .app
            .change_service_webhook(&mut self.t.conn, &admin, "webhook.set", &code(), change)
    }

    fn set_webhook(&mut self) {
        self.change_webhook(ADDRESS).unwrap();
    }

    /// The service as `ext.service.list` shows it.
    fn view(&mut self) -> Value {
        let admin = self.admin.clone();
        self.t
            .call_as(&admin, "ext.service.list", json!({}))
            .unwrap()["items"][0]
            .clone()
    }

    fn parcels(&self, now: engine::Stamp) -> Vec<engine::ext::delivery::Parcel> {
        self.t.read(|ctx| ctx.webhook_parcels(now, 100))
    }

    fn kinds(&self, now: engine::Stamp) -> Vec<String> {
        self.parcels(now)
            .iter()
            .flat_map(|p| &p.events)
            .map(|e| {
                let event = serde_json::to_value(&e.event).unwrap();
                event["kind"].as_str().unwrap().to_string()
            })
            .collect()
    }

    fn attempt(&mut self, outcome: Result<(), &str>, now: engine::Stamp) {
        let cursor = outcome.map(|()| self.parcels(now)[0].cursor.clone());
        self.t
            .app
            .record_webhook_attempt(
                &mut self.t.conn,
                &code(),
                cursor.as_ref().map_err(ToString::to_string),
                now,
            )
            .unwrap();
    }

    /// The lines «Події не доставлено» of the panel «Потребує уваги».
    fn undelivered(&mut self) -> Vec<Value> {
        let panel = self.t.ok("review.attention.list", json!({"org": self.org}));
        assert_eq!(panel.get("failed"), None, "{panel:#}");
        panel["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i.to_string().contains("Події не доставлено"))
            .cloned()
            .collect()
    }
}

#[test]
fn a_webhook_first_receives_a_resync_and_then_what_happened() {
    let mut c = with_crm();
    assert!(c.parcels(at(0)).is_empty(), "no address yet");
    c.set_webhook();
    assert_eq!(c.kinds(at(0)), ["RESYNC"]);
    c.attempt(Ok(()), at(0));
    assert!(c.parcels(at(0)).is_empty(), "everything is confirmed");

    let journal = "SELECT COUNT(*) FROM pri_core_audit_operations";
    let operations = |c: &Crm| -> i64 { c.t.conn.query_row(journal, [], |r| r.get(0)).unwrap() };
    let deal = c.deal(json!({}), json!([]));
    c.t.ok("doc.save", json!({"doc": deal}));
    assert_eq!(c.kinds(at(0)), ["SAVED"]);
    let before = operations(&c);
    c.attempt(Ok(()), at(0));
    assert!(c.parcels(at(0)).is_empty());
    assert_eq!(
        operations(&c),
        before,
        "a delivery is no operation of the journal"
    );
}

#[test]
fn a_failed_delivery_repeats_the_same_events_after_a_growing_pause() {
    let mut c = with_crm();
    c.set_webhook();
    let first = c.parcels(at(0));

    c.attempt(Err("сервіс відповів 500"), at(0));
    assert!(c.parcels(at(0)).is_empty(), "the pause is not over");
    let again = c.parcels(at(2));
    assert_eq!(again[0].cursor, first[0].cursor);
    let cursors = |p: &engine::ext::delivery::Parcel| -> Vec<_> {
        p.events.iter().map(|e| e.cursor.clone()).collect()
    };
    assert_eq!(cursors(&again[0]), cursors(&first[0]));

    c.attempt(Err("сервіс відповів 500"), at(2));
    assert!(c.parcels(at(3)).is_empty(), "the second pause is longer");
    assert_eq!(c.kinds(at(5)), ["RESYNC"]);
    let next = c.t.read(|ctx| ctx.next_webhook_attempt());
    assert!(next.is_some_and(|n| n > at(3) && n < at(5)), "{next:?}");

    c.attempt(Ok(()), at(5));
    assert_eq!(c.t.read(|ctx| ctx.next_webhook_attempt()), None);
    assert!(c.undelivered().is_empty());
}

#[test]
fn after_three_days_the_delivery_stops_and_the_panel_says_so() {
    let mut c = with_crm();
    c.set_webhook();
    c.attempt(Err("сервіс не відповів вчасно"), at(0));
    let day = 24 * 60;
    c.attempt(Err("сервіс не відповів вчасно"), at(2 * day));
    assert!(c.undelivered().is_empty(), "the attempts go on");
    assert_eq!(c.parcels(at(3 * day)).len(), 1);

    c.attempt(Err("сервіс не відповів вчасно"), at(3 * day + 1));
    assert!(c.parcels(at(30 * day)).is_empty(), "no more attempts");
    let lines = c.undelivered();
    assert_eq!(lines.len(), 1, "{lines:#?}");
    let text = lines[0].to_string();
    assert!(
        text.contains("CRM «Зв'язок»") && text.contains("не відповів вчасно"),
        "{text}"
    );

    assert_eq!(
        lines[0]["deadline"]["target"],
        json!({"kind": "SERVICE", "code": "crm"}),
        "{lines:#?}"
    );
    let view = c.view();
    assert_eq!(view["delivery"]["state"], "STOPPED", "{view:#}");
    assert_eq!(view["delivery"]["lastError"], "сервіс не відповів вчасно");
    assert_eq!(view["delivery"].get("nextAttemptAt"), None, "{view:#}");

    // The administrator starts the delivery again: what was missed comes.
    c.change_webhook(WebhookChange::Retry).unwrap();
    assert!(c.undelivered().is_empty());
    assert_eq!(c.view()["delivery"]["state"], "SENDING");
    assert_eq!(c.kinds(at(0)), ["RESYNC"]);
}

#[test]
fn a_service_that_read_the_log_itself_begins_the_three_days_anew() {
    let mut c = with_crm();
    c.set_webhook();
    let crm = c.crm.clone();
    let failing = |c: &mut Crm| {
        let admin = c.admin.clone();
        let listed = c.t.call_as(&admin, "ext.service.list", json!({})).unwrap();
        listed["items"][0]["webhook"].get("failingSince").cloned()
    };
    c.attempt(Err("сервіс не відповів вчасно"), at(0));
    assert!(failing(&mut c).is_some());

    // The service takes from the log what the webhook did not bring.
    let cursor = c.parcels(at(1))[0].cursor.clone();
    c.t.call_as(
        &crm,
        "events.ack",
        json!({"consumer": "crm", "cursor": cursor}),
    )
    .unwrap();
    assert_eq!(failing(&mut c), None, "nothing waits for the webhook");

    // Four days later one attempt fails: the failure began now, not four days ago.
    c.t.counterparty("ТОВ «Пізніший»");
    let day = 24 * 60;
    c.attempt(Err("сервіс перезапускається"), at(4 * day));
    assert!(c.undelivered().is_empty(), "the attempts go on");
    assert_eq!(c.parcels(at(4 * day + 2)).len(), 1);

    // A confirmation of what was confirmed before leaves the failure as it is.
    c.t.call_as(
        &crm,
        "events.ack",
        json!({"consumer": "crm", "cursor": cursor}),
    )
    .unwrap();
    assert!(failing(&mut c).is_some());
}

#[test]
fn a_service_that_is_off_or_has_no_address_receives_nothing() {
    let mut c = with_crm();
    c.set_webhook();
    let admin = c.admin.clone();
    let user = c.crm.user_id;
    c.t.call_as(&admin, "user.disable", json!({"id": user}))
        .unwrap();
    assert!(c.parcels(at(0)).is_empty());
    c.t.call_as(&admin, "user.enable", json!({"id": user}))
        .unwrap();
    assert_eq!(c.parcels(at(0)).len(), 1);

    let cursor = c.parcels(at(0))[0].cursor.clone();
    c.change_webhook(WebhookChange::Remove).unwrap();
    assert!(c.parcels(at(0)).is_empty());
    // A request that was on its way when the address was removed: its result changes nothing.
    c.t.app
        .record_webhook_attempt(&mut c.t.conn, &code(), Ok(&cursor), at(0))
        .unwrap();
}

#[test]
fn a_consumer_of_another_user_is_not_taken_over_by_a_webhook() {
    let mut c = with_crm();
    let admin = c.admin.clone();
    c.t.call_as(&admin, "events.ack", json!({"consumer": "crm"}))
        .unwrap();
    let e = c.change_webhook(ADDRESS).unwrap_err();
    assert!(e.to_string().contains("інший користувач"), "{e}");
    let listed = c.t.call_as(&admin, "ext.service.list", json!({})).unwrap();
    assert!(listed["items"][0].get("webhook").is_none(), "{listed:#}");
}

#[test]
fn the_state_of_a_service_is_told_from_its_key_to_its_last_event() {
    let mut c = with_crm();
    let view = c.view();
    assert_eq!(view["delivery"]["state"], "IDLE", "{view:#}");
    assert_eq!(view["roles"][0]["code"], "administrator");
    assert_eq!(view["key"]["hint"].as_str().unwrap().len(), 4);
    assert!(view.get("token").is_none() && !view.to_string().contains("secret"));

    // Without an address the service reads the events itself.
    let crm = c.crm.clone();
    c.t.call_as(&crm, "events.ack", json!({"consumer": "crm"}))
        .unwrap();
    let view = c.view();
    assert_eq!(view["delivery"]["state"], "PULL");
    assert_eq!(view["delivery"]["resync"], true);
    assert_eq!(view["delivery"].get("lastConfirmedAt"), None);

    c.set_webhook();
    c.attempt(Ok(()), at(1));
    let view = c.view();
    assert_eq!(view["delivery"]["state"], "SENDING");
    assert_eq!(view["delivery"]["waiting"], 0);
    assert_eq!(view["delivery"]["resync"], false);
    assert!(view["delivery"]["lastConfirmedAt"].is_string(), "{view:#}");

    let deal = c.deal(json!({}), json!([]));
    c.t.ok("doc.save", json!({"doc": deal}));
    c.attempt(Err("сервіс відповів 500"), at(2));
    let view = c.view();
    assert_eq!(view["delivery"]["state"], "RETRYING");
    assert_eq!(view["delivery"]["waiting"], 1);
    assert_eq!(view["delivery"]["lastError"], "сервіс відповів 500");
    assert!(view["delivery"]["nextAttemptAt"].is_string(), "{view:#}");

    let user = json!({"id": c.crm.user_id});
    let admin = c.admin.clone();
    c.t.call_as(&admin, "user.disable", user).unwrap();
    assert_eq!(c.view()["delivery"]["state"], "OFF");
    assert_eq!(c.view()["delivery"]["waiting"], 1, "the events wait");
}

#[test]
fn another_address_keeps_the_secret_and_the_journal_never_has_it() {
    let mut c = with_crm();
    for early in [WebhookChange::Secret("sealed-2"), WebhookChange::Retry] {
        let e = c.change_webhook(early).unwrap_err();
        assert!(e.to_string().contains("не задано адресу"), "{e}");
    }
    c.set_webhook();
    let secret = |c: &Crm| c.t.read(|ctx| ctx.service_webhook_secret("crm"));
    let moved = WebhookChange::Address {
        url: "https://new.example.com/",
        secret: None,
    };
    let service = c.change_webhook(moved).unwrap();
    assert_eq!(service.webhook.unwrap().url, "https://new.example.com/");
    assert_eq!(secret(&c).as_deref(), Some("sealed"));
    c.change_webhook(WebhookChange::Secret("sealed-2")).unwrap();
    assert_eq!(secret(&c).as_deref(), Some("sealed-2"));

    let journal: Vec<(String, String)> =
        c.t.conn
            .prepare(
                "SELECT action, details FROM pri_core_audit_entries
             WHERE action LIKE 'WEBHOOK%' ORDER BY id",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
    let actions: Vec<&str> = journal.iter().map(|(a, _)| a.as_str()).collect();
    assert_eq!(actions, ["WEBHOOK_SET", "WEBHOOK_SET", "WEBHOOK_SECRET"]);
    assert!(journal[1].1.contains("new.example.com"), "{journal:?}");
    assert!(!format!("{journal:?}").contains("sealed"), "{journal:?}");

    c.change_webhook(WebhookChange::Remove).unwrap();
    assert_eq!(secret(&c), None);
}

// ---- the roles of a service ----

/// Registers `crm` with the role «Лише перегляд»; the service and a document it may read.
fn with_viewer() -> (Crm, Value) {
    let mut t = app();
    let admin = t.user("Анна Коваль");
    let issued = t
        .call_as(
            &admin,
            "ext.service.create",
            json!({"code": "crm", "name": "CRM", "roles": ["viewer"]}),
        )
        .unwrap_or_else(|e| panic!("{}: {}", e.message, e.data));
    assert_eq!(issued["service"]["contract"], "2.0", "that of this build");
    let crm = actor_of(&t, &issued);
    let org = t.org("ТОВ «Альфа»");
    let cp = t.counterparty("ТОВ «Покупець»");
    let mut c = Crm {
        t,
        admin,
        crm,
        org,
        cp,
    };
    let deal = c.deal(json!({}), json!([]));
    let saved = c.save(deal, false);
    (c, saved)
}

#[test]
fn a_service_that_may_only_look_reads_a_document_and_changes_nothing() {
    let (mut c, saved) = with_viewer();
    let crm = c.crm.clone();
    let id = saved["id"].clone();
    let read = c.t.call_as(&crm, "doc.get", json!({"id": id})).unwrap();
    assert_eq!(read["header"]["amount"], "1200.00");

    let edited = saved.clone();
    let new = c.deal(json!({}), json!([]));
    for (method, params) in [
        ("doc.save", json!({"doc": edited})),
        ("doc.save", json!({"doc": new, "post": true})),
        ("doc.post", json!({"id": id})),
        (
            "catalog.save",
            json!({"type": "counterparty", "item": {"name": "ТОВ «Інший»", "data": {"kind": "LEGAL"}}}),
        ),
    ] {
        let e = c.t.call_as(&crm, method, params).unwrap_err();
        assert_eq!(e.code, 1007, "{method}: {}", e.message);
    }
}

#[test]
fn a_service_keeps_its_own_fields_and_its_own_events_whatever_its_role_is() {
    let (mut c, _) = with_viewer();
    let (crm, admin) = (c.crm.clone(), c.admin.clone());
    let define =
        json!({"targetKind": "DOCUMENT", "target": "test_deal", "definition": crm_fields()});
    c.t.call_as(&crm, "ext.define", define.clone()).unwrap();
    register(&mut c.t, &admin, "bi", "BI");
    let mut foreign = define;
    foreign["service"] = json!("bi");
    assert_eq!(
        c.t.call_as(&crm, "ext.define", foreign).unwrap_err().code,
        1007
    );

    c.t.call_as(&crm, "events.ack", json!({"consumer": "crm"}))
        .unwrap();
    let page =
        c.t.call_as(&crm, "events.since", json!({"consumer": "crm"}))
            .unwrap();
    assert_eq!(page["events"][0]["event"]["kind"], "RESYNC");
    c.t.call_as(
        &crm,
        "events.ack",
        json!({"consumer": "crm", "cursor": page["cursor"]}),
    )
    .unwrap();
    let deal = c.deal(json!({}), json!([]));
    c.save(deal, true);
    let page =
        c.t.call_as(&crm, "events.since", json!({"consumer": "crm"}))
            .unwrap();
    assert!(page.to_string().contains("POSTED"), "{page:#}");

    // Another reader of the log is no business of this service, and people need the permission.
    let e =
        c.t.call_as(&crm, "events.ack", json!({"consumer": "spare"}))
            .unwrap_err();
    assert_eq!(e.code, 1007, "{}", e.message);
    let viewer = c.t.ok(
        "user.create",
        json!({"name": "Ігор Перегляд", "password": "пароль-тесту", "roles": ["viewer"]}),
    );
    let viewer = Actor::user(
        Id::parse(viewer["id"].as_str().unwrap()).unwrap(),
        "Ігор Перегляд",
    );
    for method in ["events.since", "events.ack"] {
        let e =
            c.t.call_as(&viewer, method, json!({"consumer": "igor"}))
                .unwrap_err();
        assert_eq!(e.code, 1007, "{method}: {}", e.message);
    }
}

#[test]
fn the_administrator_changes_the_roles_of_a_service_and_it_always_has_one() {
    let (mut c, saved) = with_viewer();
    let (crm, admin) = (c.crm.clone(), c.admin.clone());
    let user = c.crm.user_id;
    let set = |c: &mut Crm, who: &Actor, roles: Value| {
        c.t.call_as(
            who,
            "access.userRoles.set",
            json!({"user": user, "roles": roles}),
        )
    };
    assert_eq!(
        set(&mut c, &crm, json!(["administrator"]))
            .unwrap_err()
            .code,
        1007,
        "a service does not raise itself"
    );
    assert_eq!(set(&mut c, &admin, json!([])).unwrap_err().code, 1001);
    set(&mut c, &admin, json!(["accountant"])).unwrap();
    assert_eq!(c.view()["roles"][0]["code"], "accountant");
    c.t.call_as(&crm, "doc.post", json!({"id": saved["id"]}))
        .unwrap();

    for roles in [json!([]), json!(["нема"])] {
        let e =
            c.t.call_as(
                &admin,
                "ext.service.create",
                json!({"code": "bi", "name": "BI", "roles": roles}),
            )
            .unwrap_err();
        assert_eq!(e.code, 1001, "{}", e.message);
        assert!(e.data.to_string().contains("\"roles\""), "{}", e.data);
    }
    assert!(
        c.t.read(|ctx| ctx.service_opt("bi")).is_none(),
        "a refused registration leaves nothing"
    );
}

#[test]
fn every_error_of_a_registration_is_reported_at_once() {
    let mut t = app();
    let admin = t.user("Анна Коваль");
    register(&mut t, &admin, "crm", "CRM");
    let e = t
        .call_as(
            &admin,
            "ext.service.create",
            json!({"code": "crm", "name": "crm", "contract": "9.0"}),
        )
        .unwrap_err();
    for field in ["code", "name", "contract"] {
        assert!(
            e.data.to_string().contains(&format!("\"{field}\"")),
            "{field}: {}",
            e.data
        );
    }
}
