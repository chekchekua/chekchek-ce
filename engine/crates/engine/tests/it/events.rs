//! The event log (`engine::platform::events`): what is recorded in the transaction of an action and
//! what is not, reading and confirming it (`events.since`, `events.ack`), a reader that lagged or
//! whose database was replaced, the rights, and the delivery to the modules of the build.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use engine::platform::base_meta;
use engine::platform::events::{Event, consumers, log};
use engine::prelude::*;
use engine::testing::TestApp;
use pretty_assertions::assert_eq;
use proptest::prelude::*;
use serde_json::json;

const CRM: &str = "crm";

/// Registers the service [`CRM`] and confirms its first `RESYNC`.
fn listen(t: &mut TestApp) {
    let registered = t.ok("events.ack", json!({"consumer": CRM}));
    assert_eq!(registered, json!({"consumer": CRM}), "no place in the log");
    let first = read(t);
    assert_eq!(kinds(&first), ["RESYNC"]);
    ack(t, &first);
}

fn read(t: &mut TestApp) -> Value {
    t.ok("events.since", json!({"consumer": CRM}))
}

fn ack(t: &mut TestApp, page: &Value) {
    t.ok(
        "events.ack",
        json!({"consumer": CRM, "cursor": page["cursor"]}),
    );
}

/// Reads and confirms the next page; returns its kinds.
fn take(t: &mut TestApp) -> Vec<String> {
    let page = read(t);
    ack(t, &page);
    kinds(&page)
}

fn kinds(page: &Value) -> Vec<String> {
    page["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["event"]["kind"].as_str().unwrap().to_string())
        .collect()
}

fn recorded(t: &TestApp) -> i64 {
    t.conn
        .query_row("SELECT COUNT(*) FROM sys_core_events", [], |r| r.get(0))
        .unwrap()
}

fn draft(t: &mut TestApp, org: Id, amount: &str) -> Id {
    let supplier = t.counterparty("ТОВ «Постачальник»");
    let doc = draft_json(t, org, supplier, amount);
    id_of(&t.save_doc(doc, false))
}

fn draft_json(t: &TestApp, org: Id, supplier: Id, amount: &str) -> Value {
    let mut doc = t.doc_json(
        "manual_operation",
        org,
        "2026-03-10",
        json!({}),
        json!({"entries": [{"dr": "92", "cr": "631", "crSub1": supplier, "amount": amount}]}),
    );
    doc["comment"] = json!("Послуги");
    doc
}

fn id_of(v: &Value) -> Id {
    Id::parse(v["id"].as_str().unwrap()).unwrap()
}

/// The events of the actions of a document, a card and a month, with what they are about.
#[test]
fn an_action_leaves_its_event() {
    let mut t = TestApp::new();
    let org = t.org("ТОВ «Події»");
    let doc = draft(&mut t, org, "100");
    listen(&mut t);

    t.ok("doc.post", json!({"id": doc}));
    t.ok("doc.post", json!({"id": doc}));
    t.ok("doc.unpost", json!({"id": doc}));
    t.ok("doc.post", json!({"id": doc}));
    t.ok("doc.markDeleted", json!({"id": doc, "mark": true}));
    t.ok("doc.markDeleted", json!({"id": doc, "mark": false}));

    let page = read(&mut t);
    assert_eq!(
        kinds(&page),
        [
            "POSTED",
            "REPOSTED",
            "UNPOSTED",
            "POSTED",
            "UNPOSTED",
            "MARKED_FOR_DELETION",
            "UNMARKED"
        ]
    );
    let first = &page["events"][0];
    assert_eq!(
        first["event"],
        json!({"kind": "POSTED", "doc": doc, "type": "manual_operation", "org": org,
               "date": "2026-03-10"})
    );
    assert_eq!(first["by"], json!(Actor::system().user_id));
    assert_eq!(page["more"], false);
    ack(&mut t, &page);

    let card = t.counterparty("ТОВ «Нова картка»");
    t.ok(
        "catalog.markDeleted",
        json!({"type": "counterparty", "id": card, "mark": true}),
    );
    let page = read(&mut t);
    assert_eq!(kinds(&page), ["CATALOG_SAVED", "CATALOG_SAVED"]);
    assert_eq!(
        page["events"][0]["event"],
        json!({"kind": "CATALOG_SAVED", "type": "counterparty", "id": card})
    );
}

#[test]
fn a_closed_and_a_reopened_month_are_events() {
    let mut t = TestApp::new();
    let org = t.org("ТОВ «Закриття»");
    t.manual(org, "2026-01-15", &[("92", "631", "400")]);
    listen(&mut t);
    let months = |page: &Value, kind: &str| -> Vec<Value> {
        page["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["event"]["kind"] == kind)
            .map(|e| e["event"]["month"].clone())
            .collect()
    };

    for period in ["2026-01", "2026-02"] {
        let closed = t.close_month(json!({"org": org, "period": period}));
        assert_eq!(closed["closed"], true, "{closed:#}");
    }
    let page = read(&mut t);
    assert_eq!(months(&page, "PERIOD_CLOSED"), ["2026-01", "2026-02"]);
    ack(&mut t, &page);

    // Opening a month opens the later ones.
    t.ok(
        "closing.month.reopen",
        json!({"org": org, "period": "2026-01"}),
    );
    let mut reopened = months(&read(&mut t), "PERIOD_REOPENED");
    reopened.sort_by_key(Value::to_string);
    assert_eq!(reopened, ["2026-01", "2026-02"]);
}

/// Whatever rolls the action back rolls back its event: a dry run, a refused call, a failed
/// transaction and a failed part of one that is kept.
#[test]
fn an_action_that_is_rolled_back_leaves_no_event() {
    let mut t = TestApp::new();
    let org = t.org("ТОВ «Відкат»");
    let doc = draft(&mut t, org, "100");
    let other = draft(&mut t, org, "200");
    listen(&mut t);

    t.ok("doc.post", json!({"id": doc, "dryRun": true}));
    let nowhere = t.counterparty("ТОВ «Без рядків»");
    assert_eq!(take(&mut t), ["CATALOG_SAVED"], "only the card");
    let mut refused = draft_json(&t, org, nowhere, "1");
    refused["tables"]["entries"][0]["dr"] = json!("9999");
    t.err("doc.save", json!({"doc": refused, "post": true}));
    let failed = t.try_write(|ctx| {
        ctx.post_document(&doc)?;
        Err::<(), _>(Error::business("ні"))
    });
    assert!(failed.is_err());
    assert_eq!(take(&mut t), Vec::<String>::new());

    t.write(|ctx| {
        let part = ctx.try_savepoint(|ctx| {
            ctx.post_document(&doc)?;
            Err::<(), _>(Error::business("ні"))
        })?;
        assert!(part.is_err());
        ctx.post_document(&other)?;
        Ok(())
    });
    let page = read(&mut t);
    assert_eq!(kinds(&page), ["POSTED"]);
    assert_eq!(page["events"][0]["event"]["doc"], json!(other));
}

/// Nobody reads the log, so nothing is written: the seeding of a demo database and a database
/// without services do not grow. The first reader is told that it starts from a gap.
#[test]
fn the_log_is_kept_only_for_a_reader() {
    let mut t = TestApp::new();
    let org = t.org("ТОВ «Тиша»");
    t.manual(org, "2026-01-15", &[("92", "631", "400")]);
    assert_eq!(recorded(&t), 0);

    listen(&mut t);
    t.manual(org, "2026-01-16", &[("92", "631", "400")]);
    assert_eq!(kinds(&read(&mut t)).last().unwrap(), "POSTED");

    assert!(consumers::remove(&t.conn, CRM, t.app.stamp()).unwrap());
    assert_eq!(recorded(&t), 0, "no reader, no rows");
    t.manual(org, "2026-01-17", &[("92", "631", "400")]);
    assert_eq!(recorded(&t), 0);
}

/// The pages of `limit`, a cursor inside a page, a repeated confirmation and one that comes late.
#[test]
fn a_reader_confirms_what_it_handled() {
    let mut t = TestApp::new();
    let org = t.org("ТОВ «Сторінки»");
    let doc = draft(&mut t, org, "100");
    listen(&mut t);
    for method in ["doc.post", "doc.unpost", "doc.post"] {
        t.ok(method, json!({"id": doc}));
    }

    let two = t.ok("events.since", json!({"consumer": CRM, "limit": 2}));
    assert_eq!(kinds(&two), ["POSTED", "UNPOSTED"]);
    assert_eq!(two["more"], true);
    // Unconfirmed events come again: at least once.
    assert_eq!(
        t.ok("events.since", json!({"consumer": CRM, "limit": 2})),
        two
    );
    // The reader handled one event and stopped.
    ack(&mut t, &two["events"][0]);
    assert_eq!(kinds(&read(&mut t)), ["UNPOSTED", "POSTED"]);

    let last = read(&mut t);
    assert_eq!(last["more"], false);
    ack(&mut t, &last);
    let late = t.ok(
        "events.ack",
        json!({"consumer": CRM, "cursor": two["cursor"]}),
    );
    assert_eq!(late["cursor"], last["cursor"], "the place never moves back");
    assert_eq!(kinds(&read(&mut t)), Vec::<String>::new());
    assert_eq!(recorded(&t), 0, "what everybody confirmed is not kept");

    // Reading by a cursor of its own: an event confirmed by everybody is gone.
    let old = t.ok(
        "events.since",
        json!({"consumer": CRM, "cursor": two["events"][0]["cursor"]}),
    );
    assert_eq!(kinds(&old), ["RESYNC"]);
    assert_eq!(old["cursor"], last["cursor"]);
}

/// The registration is a change of the database in its journal; moving the cursor is not one.
#[test]
fn a_confirmation_is_not_a_change_of_the_books() {
    let mut t = TestApp::new();
    let operations = |t: &TestApp| -> i64 {
        t.conn
            .query_row("SELECT COUNT(*) FROM pri_core_audit_operations", [], |r| {
                r.get(0)
            })
            .unwrap()
    };
    let before = operations(&t);
    t.ok("events.ack", json!({"consumer": CRM}));
    assert_eq!(operations(&t), before + 1);
    t.changes.clear();

    let page = read(&mut t);
    ack(&mut t, &page);
    t.ok("events.ack", json!({"consumer": CRM}));
    assert_eq!(operations(&t), before + 1);
    assert_eq!(t.changes, Vec::new());
}

/// The reader fell behind the retention: the log is no longer kept for it, it is told to read
/// everything again, and its confirmation opens the log.
#[test]
fn a_reader_behind_the_retention_starts_over() {
    let mut t = TestApp::new();
    let org = t.org("ТОВ «Відставання»");
    let doc = draft(&mut t, org, "100");
    listen(&mut t);
    t.ok("doc.post", json!({"id": doc}));
    t.ok("doc.unpost", json!({"id": doc}));

    let later = t
        .app
        .stamp()
        .after(chrono::Duration::days(log::KEEP_DAYS + 1));
    assert_eq!(log::purge(&t.conn, later).unwrap(), 2);
    let lapsed = consumers::registered(&t.conn, CRM).unwrap();
    assert_eq!(
        lapsed.state,
        engine::platform::events::ConsumerState::Lapsed
    );
    t.ok("doc.post", json!({"id": doc}));
    assert_eq!(recorded(&t), 0, "the log is not kept for a lapsed reader");

    let page = read(&mut t);
    assert_eq!(kinds(&page), ["RESYNC"]);
    t.ok("doc.unpost", json!({"id": doc}));
    ack(&mut t, &page);
    // The actions between that answer and its confirmation were not recorded either.
    assert_eq!(take(&mut t), ["RESYNC"]);
    t.ok("doc.post", json!({"id": doc}));
    assert_eq!(take(&mut t), ["POSTED"]);
}

/// A reader is kept its events by the count too: the oldest go, the newest stay.
#[test]
fn the_log_has_a_bound() {
    let mut t = TestApp::new();
    let org = t.org("ТОВ «Межа»");
    let doc = draft(&mut t, org, "100");
    listen(&mut t);
    for method in ["doc.post", "doc.unpost", "doc.post"] {
        t.ok(method, json!({"id": doc}));
    }
    let long_ago = t.app.stamp().before(chrono::Duration::days(1));
    assert_eq!(log::purge_with(&t.conn, long_ago, 3).unwrap(), 0);
    assert_eq!(kinds(&read(&mut t)).len(), 3);
    assert_eq!(log::purge_with(&t.conn, long_ago, 2).unwrap(), 3);
    assert_eq!(kinds(&read(&mut t)), ["RESYNC"]);
}

/// A database that was restored, reset or copied has another generation: the old cursors are not
/// places in its log.
#[test]
fn another_generation_starts_over() {
    let mut t = TestApp::new();
    let org = t.org("ТОВ «Копія»");
    let doc = draft(&mut t, org, "100");
    listen(&mut t);
    t.ok("doc.post", json!({"id": doc}));
    let before = read(&mut t);
    base_meta::renew_generation(&t.conn).unwrap();

    let page = read(&mut t);
    assert_eq!(kinds(&page), ["RESYNC"]);
    let e = t.err(
        "events.ack",
        json!({"consumer": CRM, "cursor": before["cursor"]}),
    );
    assert_eq!(
        (e.code, e.data["messages"][0]["field"].as_str()),
        (1001, Some("cursor"))
    );
    ack(&mut t, &page);
    t.ok("doc.unpost", json!({"id": doc}));
    assert_eq!(take(&mut t), ["UNPOSTED"]);
}

/// The log and the place of the reader are in the database: another process goes on from them.
#[test]
fn the_log_survives_a_restart() {
    let mut t = TestApp::new();
    let org = t.org("ТОВ «Перезапуск»");
    let doc = draft(&mut t, org, "100");
    listen(&mut t);
    t.ok("doc.post", json!({"id": doc}));

    let dir = std::env::temp_dir().join(format!("events-restart-{}", Id::new()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("base.db");
    engine::testing::copy_base(&t.conn, &path);
    t.conn = TestApp::new().app.open(&path).unwrap();
    t.ok("doc.unpost", json!({"id": doc}));
    drop(std::mem::replace(
        &mut t.conn,
        store::open_in_memory().unwrap(),
    ));
    t.conn = t.app.open(&path).unwrap();
    assert_eq!(take(&mut t), ["POSTED", "UNPOSTED"]);

    t.conn = store::open_in_memory().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A kind written by a later build is left out of the page, and its cursor passes it.
#[test]
fn an_unknown_event_is_skipped() {
    let mut t = TestApp::new();
    let org = t.org("ТОВ «Новий вид»");
    let doc = draft(&mut t, org, "100");
    listen(&mut t);
    engine::testing::unguarded(|| {
        t.conn.execute(
            "INSERT INTO sys_core_events(at, kind, data, user_id)
             SELECT '2099-01-01T00:00:00.000Z', 'STOCK_COUNTED', '{\"lines\":[1]}', id
             FROM pri_core_users LIMIT 1",
            [],
        )
    })
    .unwrap();
    let page = read(&mut t);
    assert_eq!((kinds(&page), &page["more"]), (vec![], &json!(false)));
    ack(&mut t, &page);
    t.ok("doc.post", json!({"id": doc}));
    assert_eq!(take(&mut t), ["POSTED"]);
}

#[test]
fn the_parameters_of_a_reader_are_checked() {
    let mut t = TestApp::new();
    let e = t.err("events.since", json!({"consumer": "nobody"}));
    assert_eq!(e.code, 1004, "{}", e.message);
    // The names of the modules' consumers are not for services.
    let e = t.err("events.ack", json!({"consumer": "module:trade"}));
    assert_eq!(
        (e.code, e.data["messages"][0]["field"].as_str()),
        (1001, Some("consumer"))
    );
    t.ok("events.ack", json!({"consumer": CRM}));
    let generation = base_meta::generation(&t.conn).unwrap();
    for cursor in ["17", &format!("{generation}:17")] {
        let e = t.err("events.ack", json!({"consumer": CRM, "cursor": cursor}));
        assert_eq!(
            (e.code, e.data["messages"][0]["field"].as_str()),
            (1001, Some("cursor"))
        );
    }
}

/// A reader needs the right to the settings of the program, and it is the reader of its user.
#[test]
fn a_reader_belongs_to_its_user() {
    let mut t = TestApp::new();
    let service = t.user("Сервіс CRM");
    let other = t.user("Інша людина");
    let clerk = t.user("Без права");
    t.ok(
        "access.userRoles.set",
        json!({"user": clerk.user_id, "roles": ["viewer"]}),
    );
    let me = json!({"consumer": CRM});

    t.call_as(&service, "events.ack", me.clone()).unwrap();
    for method in ["events.since", "events.ack"] {
        let e = t.call_as(&other, method, me.clone()).unwrap_err();
        assert_eq!(
            (e.code, e.data["messages"][0]["field"].as_str()),
            (1001, Some("consumer"))
        );
        let e = t.call_as(&clerk, method, me.clone()).unwrap_err();
        assert_eq!(e.code, 1007, "{}", e.message);
    }
    t.call_as(&service, "events.since", me).unwrap();
}

/// A module that listens: what it heard, and whether it fails now.
#[derive(Clone, Default)]
struct Heard {
    events: Arc<Mutex<Vec<Event>>>,
    failing: Arc<Mutex<bool>>,
}

impl Heard {
    fn app(&self) -> TestApp {
        let heard = self.clone();
        TestApp::builder()
            .configure(move |m| {
                let heard = heard.clone();
                m.on_event(move |ctx, record| {
                    heard.events.lock().unwrap().push(record.event.clone());
                    if let Event::Posted { doc, .. } = &record.event {
                        // A card of the module, kept next to the document.
                        ctx.save_catalog_item("counterparty", card_of(doc))?;
                    }
                    if *heard.failing.lock().unwrap() {
                        return Err(Error::business("сервіс модуля не відповідає"));
                    }
                    Ok(())
                });
            })
            .build()
    }

    fn take(&self) -> Vec<Event> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }

    fn fail(&self, failing: bool) {
        *self.failing.lock().unwrap() = failing;
    }
}

fn card_of(doc: &Id) -> engine::CatalogItemInput {
    serde_json::from_value(json!({
        "name": format!("Документ {doc}"),
        "data": {"kind": "LEGAL"},
    }))
    .unwrap()
}

fn cards(t: &TestApp) -> i64 {
    t.conn
        .query_row(
            "SELECT COUNT(*) FROM pri_core_catalog_items WHERE name LIKE 'Документ %'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

fn deliver(t: &mut TestApp) -> engine::platform::events::Delivered {
    t.app.clone().deliver_events(&mut t.conn).unwrap()
}

/// The handler runs after the commit, outside the call, once per event; its writes in the database
/// are one with its cursor. The events of its own writes reach it like any others.
#[test]
fn a_module_hears_an_event_after_the_commit() {
    let heard = Heard::default();
    let mut t = heard.app();
    assert!(t.app.listens_to_events());
    let org = t.org("ТОВ «Модуль»");
    let doc = draft(&mut t, org, "100");
    assert_eq!(recorded(&t), 0, "the log opens with the first delivery");

    assert_eq!(deliver(&mut t).handled, 1);
    assert_eq!(heard.take(), [Event::Resync]);
    t.ok("doc.post", json!({"id": doc}));
    assert_eq!(heard.take(), [], "never inside the call");

    let delivered = deliver(&mut t);
    assert_eq!((delivered.handled, delivered.failed), (2, 0));
    let events = heard.take();
    assert!(matches!(&events[0], Event::Posted { doc: d, .. } if *d == doc));
    assert!(matches!(&events[1], Event::CatalogSaved { .. }));
    assert_eq!(cards(&t), 1);
    assert_eq!(deliver(&mut t).handled, 0);
    assert_eq!(heard.take(), []);
    assert_eq!(recorded(&t), 0, "handled events are not kept");
}

/// The server takes the write connection only when something is due: a new reader, a new event, the
/// end of the pause after a failure.
#[test]
fn the_next_delivery_is_now_after_a_pause_or_after_a_write() {
    let heard = Heard::default();
    let mut t = heard.app();
    let next = |t: &TestApp| t.app.next_delivery(&t.conn).unwrap();
    let org = t.org("ТОВ «Черга»");
    let doc = draft(&mut t, org, "100");
    assert!(next(&t).unwrap() <= t.app.stamp(), "a new reader");
    deliver(&mut t);
    assert_eq!(next(&t), None);

    t.ok("doc.post", json!({"id": doc}));
    assert!(next(&t).unwrap() <= t.app.stamp(), "a new event");
    heard.fail(true);
    deliver(&mut t);
    let consumer = consumers::registered(&t.conn, "module:test").unwrap();
    assert_eq!(next(&t).map(String::from), consumer.retry_at);
    assert!(next(&t).unwrap() > t.app.stamp(), "the pause");
}

/// A handler that fails writes nothing, does not touch the action, and gets the same event again
/// after a pause.
#[test]
fn a_failed_event_is_repeated_after_a_pause() {
    let heard = Heard::default();
    let mut t = heard.app();
    let org = t.org("ТОВ «Збій»");
    let doc = draft(&mut t, org, "100");
    deliver(&mut t);
    heard.take();
    t.ok("doc.post", json!({"id": doc}));

    heard.fail(true);
    let delivered = deliver(&mut t);
    assert_eq!((delivered.handled, delivered.failed), (0, 1));
    assert_eq!(cards(&t), 0, "the write of the failed handler is undone");
    assert_eq!(t.ok("doc.get", json!({"id": doc}))["status"], "POSTED");
    let consumer = consumers::registered(&t.conn, "module:test").unwrap();
    assert_eq!(consumer.failures, 1);
    assert!(consumer.last_error.unwrap().contains("не відповідає"));

    heard.fail(false);
    heard.take();
    assert_eq!(deliver(&mut t).handled, 0, "the pause is not over");
    engine::testing::unguarded(|| {
        t.conn.execute(
            "UPDATE sys_core_event_consumers SET retry_at = '2000-01-01T00:00:00.000Z'",
            [],
        )
    })
    .unwrap();
    assert_eq!(deliver(&mut t).handled, 2);
    assert!(matches!(heard.take()[0], Event::Posted { .. }));
    assert_eq!(cards(&t), 1);
    let consumer = consumers::registered(&t.conn, "module:test").unwrap();
    assert_eq!((consumer.failures, consumer.last_error), (0, None));
}

/// What a reader does between the actions of the users.
#[derive(Debug, Clone, Copy)]
enum Move {
    Save(usize),
    Post(usize),
    Unpost(usize),
    Mark(usize, bool),
    /// Posts and rolls back.
    TryPost(usize),
    DryPost(usize),
    /// Reads at most so many events, handles and confirms them.
    Read(usize),
    /// Reads, handles, and stops before the confirmation.
    ReadOnly(usize),
    /// The purge leaves so many last events.
    Purge(i64),
    Restore,
}

const DOCS: usize = 2;

fn moves() -> impl Strategy<Value = Vec<Move>> {
    let doc = 0..DOCS;
    let one = prop_oneof![
        doc.clone().prop_map(Move::Save),
        doc.clone().prop_map(Move::Post),
        doc.clone().prop_map(Move::Post),
        doc.clone().prop_map(Move::Unpost),
        (doc.clone(), any::<bool>()).prop_map(|(d, m)| Move::Mark(d, m)),
        doc.clone().prop_map(Move::TryPost),
        doc.prop_map(Move::DryPost),
        (1usize..4).prop_map(Move::Read),
        (1usize..4).prop_map(Move::ReadOnly),
        (0i64..3).prop_map(Move::Purge),
        Just(Move::Restore),
    ];
    prop::collection::vec(one, 1..14)
}

/// What the reader knows of the documents: `(posted, marked)`.
type Known = BTreeMap<String, (bool, bool)>;

fn stored(t: &TestApp) -> Known {
    let mut stmt = t
        .conn
        .prepare("SELECT id, status = 'POSTED', deletion_mark FROM pri_core_documents")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// Handles a page as a service does: a `RESYNC` reads everything again, an event changes what it
/// names.
fn handle(t: &TestApp, known: &mut Known, page: &Value) {
    for record in page["events"].as_array().unwrap() {
        let event = &record["event"];
        let state = event["doc"]
            .as_str()
            .map(|doc| known.entry(doc.to_string()).or_default());
        match (event["kind"].as_str().unwrap(), state) {
            ("RESYNC", _) => *known = stored(t),
            ("POSTED" | "REPOSTED", Some(state)) => state.0 = true,
            ("UNPOSTED", Some(state)) => state.0 = false,
            ("MARKED_FOR_DELETION", Some(state)) => state.1 = true,
            ("UNMARKED", Some(state)) => state.1 = false,
            ("SAVED", Some(_)) => {}
            (kind, _) => panic!("{kind}"),
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]

    /// Whatever the users do and however the reader lags, stops or repeats, a reader that has read
    /// to the end knows the same documents as the database.
    #[test]
    fn a_reader_that_caught_up_knows_the_state_of_the_books(moves in moves()) {
        let mut t = TestApp::new();
        let org = t.org("ТОВ «Модель»");
        let docs: Vec<Id> = (0..DOCS).map(|_| draft(&mut t, org, "100")).collect();
        t.ok("events.ack", json!({"consumer": CRM}));
        let mut known = Known::new();

        for step in moves {
            // A refused action (a posted document marked twice, …) is an action that did not happen.
            match step {
                Move::Save(d) => {
                    let doc = t.ok("doc.get", json!({"id": docs[d]}));
                    let _ = t.call("doc.save", json!({"doc": doc}));
                }
                Move::Post(d) => { let _ = t.call("doc.post", json!({"id": docs[d]})); }
                Move::Unpost(d) => { let _ = t.call("doc.unpost", json!({"id": docs[d]})); }
                Move::Mark(d, mark) => {
                    let _ = t.call("doc.markDeleted", json!({"id": docs[d], "mark": mark}));
                }
                Move::TryPost(d) => {
                    let _ = t.try_write(|ctx| {
                        ctx.post_document(&docs[d])?;
                        Err::<(), _>(Error::business("ні"))
                    });
                }
                Move::DryPost(d) => {
                    let _ = t.call("doc.post", json!({"id": docs[d], "dryRun": true}));
                }
                Move::Read(limit) | Move::ReadOnly(limit) => {
                    let page = t.ok("events.since", json!({"consumer": CRM, "limit": limit}));
                    handle(&t, &mut known, &page);
                    if matches!(step, Move::Read(_)) {
                        ack(&mut t, &page);
                    }
                }
                Move::Purge(keep) => {
                    let long_ago = t.app.stamp().before(chrono::Duration::days(1));
                    log::purge_with(&t.conn, long_ago, keep).unwrap();
                }
                Move::Restore => { base_meta::renew_generation(&t.conn).unwrap(); }
            }
        }

        loop {
            let page = read(&mut t);
            if page["events"].as_array().unwrap().is_empty() {
                break;
            }
            handle(&t, &mut known, &page);
            ack(&mut t, &page);
        }
        prop_assert_eq!(known, stored(&t));
    }
}

/// How much the log adds to a posting, for the report of the change: the same postings with nobody
/// listening and with a reader, by turns. The steps of the SQLite machine do not depend on the load
/// of the computer, the time does.
///
/// `cargo nextest run --workspace -E 'test(events::the_cost)' --run-ignored only --no-capture`
#[test]
#[ignore = "a measurement, not a check"]
fn the_cost_of_an_event() {
    const ROUNDS: usize = 6;
    const POSTINGS: usize = 100;
    let mut t = TestApp::new();
    let org = t.org("ТОВ «Замір»");
    let docs: Vec<Id> = (0..POSTINGS).map(|_| draft(&mut t, org, "100")).collect();
    let post = |t: &mut TestApp| {
        let counter = store::perf::count_on(&mut t.conn).unwrap();
        let started = std::time::Instant::now();
        for doc in &docs {
            t.ok("doc.post", json!({"id": doc}));
        }
        let ms = started.elapsed().as_secs_f64() * 1000.0 / POSTINGS as f64;
        let sql = counter.finish(&mut t.conn).unwrap();
        (ms, sql.vm_steps / POSTINGS as u64)
    };
    post(&mut t);

    let (mut silent, mut heard) = (Vec::new(), Vec::new());
    for _ in 0..ROUNDS {
        silent.push(post(&mut t));
        t.ok("events.ack", json!({"consumer": CRM}));
        heard.push(post(&mut t));
        let bytes: f64 = t
            .conn
            .query_row(
                "SELECT AVG(LENGTH(at) + LENGTH(kind) + LENGTH(data) + LENGTH(user_id) + 10)
                 FROM sys_core_events",
                [],
                |r| r.get(0),
            )
            .unwrap();
        println!("rows {} of {bytes:.0} bytes", recorded(&t));
        consumers::remove(&t.conn, CRM, t.app.stamp()).unwrap();
    }
    for (name, mut runs) in [("nobody listens", silent), ("a reader", heard)] {
        runs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (ms, steps) = runs[ROUNDS / 2];
        println!("{name}: {ms:.3} ms and {steps} VM steps per posting (median of {ROUNDS})");
    }
}
