//! The tests of the dispatcher.

use engine::usecase::ReadClass;
use engine::users::TokenAccess;
use engine::{App, Error};
use rpc_kit::{Id, WireError};
use serde_json::{Value, json};

use super::features;
use super::features::{Completion, LOGIN_SCREEN, REWRITE_A_BASE};
use crate::auth::{Caller, SINGLE_BASE};
use crate::pool::Route;
use crate::services::Services;
use crate::usecases;
use crate::usecases::Ctx;

use super::answer::{Fallback, refused};
use super::hide::{Hidden, hide_secrets, secret_values};
use super::plan::{is_public, plan, queue_of, route_of};
use super::server_path::shutdown_of;
use super::session::resolve_caller;
use super::standing::{QueueWithoutSession, queue_without_session};
use super::token::{Presented, with_stored_level};
use super::trial::{dry_run_owner, limit_dry_runs};
use super::{Dispatch, Parsed, handle_message_as, handle_parsed_as, parse};
use engine::usecase::Effect;

/// A call's route and class are properties of its method's type. The «Потребує уваги» signals,
/// light and heavy, read what is ready first (`FastOrComputes`: the first phase is interactive,
/// and the server computes a unit in a second phase only when it must); a print (a read with
/// `Receipt::File`) runs on a reader; a command goes to the writer.
#[test]
fn the_signals_are_interactive_first() {
    let app = crate::build_app_of(&edition_community::EDITION, Some(":memory:")).expect("app");
    let signals = app.rpc_method("review.signal.list").expect("the method");
    let org = engine::kernel::Id::new();
    let class = |params: Value| signals.ext().class_of_call(&app, &params);
    assert_eq!(
        class(json!({"org": org, "section": "sales", "cost": "LIGHT"})),
        ReadClass::Fast
    );
    assert_eq!(
        class(json!({"org": org, "section": "sales"})),
        ReadClass::Fast
    );
    for (method, route) in [
        ("review.signal.list", Route::Read),
        ("print.document", Route::Read),
        ("doc.get", Route::Read),
        ("doc.save", Route::Write),
    ] {
        assert_eq!(
            route_of(&app, usecases::Methods::PROGRAM, method, false).0,
            route,
            "{method}"
        );
    }
}

/// A print is a read with a receipt (`Receipt::File`) and runs on a reader. If the export
/// contains personal data, it is recorded by a short write after the lease, before the response
/// is given; a print without personal data never reaches the writer.
#[test]
fn an_export_of_personal_data_is_recorded_after_the_read() {
    let app = crate::build_app_of(&edition_community::EDITION, Some(":memory:")).expect("app");
    let conn = app.open_in_memory().expect("db");
    let state = crate::AppState::new(app, conn);
    let (app, sv) = (state.app(), state.services());
    let caller = Caller::local();
    let call = |method: &str, params: Value| -> (Value, usize) {
        let text = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let mut h = handle_message_as(app, sv, &text.to_string(), &caller);
        let later = h.answers.len();
        h.complete_answers(app, sv);
        let response = h.output.response.expect("a response");
        assert!(response.get("error").is_none(), "{method}: {response:#}");
        (response["result"].clone(), later)
    };
    let org = call(
        "catalog.save",
        json!({"type": "organization", "item": {"name": "ТОВ «Вивантаження»", "data": {
            "edrpou": "14360570", "vatPayer": false, "taxSystem": "GENERAL"}}}),
    )
    .0["id"]
        .clone();
    let exports = || {
        call(
            "audit.operation.list",
            json!({"kinds": ["PERSONAL_EXPORT"]}),
        )
        .0["items"]
            .as_array()
            .map_or(0, Vec::len)
    };
    assert_eq!(
        route_of(app, usecases::Methods::PROGRAM, "print.reportXlsx", false).0,
        Route::Read
    );
    let params = json!({"org": org, "from": "2026-10-01", "to": "2026-10-31"});
    // The payroll sheet contains personal data: one record, deferred until after the read.
    let (file, later) = call(
        "print.reportXlsx",
        json!({"code": "payroll.sheet", "params": params}),
    );
    assert!(file["base64"].is_string(), "{file}");
    assert_eq!(
        later, 1,
        "the record of the export waits for the end of the read"
    );
    assert_eq!(exports(), 1);
    // The trial balance contains none: no record, nothing left for the writer.
    let (_, later) = call(
        "print.reportXlsx",
        json!({"code": "trial_balance", "params": params}),
    );
    assert_eq!(later, 0);
    assert_eq!(exports(), 1);
}

/// The answer for a document saved under the message's write lease is deferred until after the
/// lease: the dispatcher responds with the engine's stand-in and keeps the pending answer in
/// [`Handled::answers`]; once the lease is given back, [`Handled::complete_answers`] puts the
/// whole document for the form into the response. Without this step the answer would be built
/// under the lease: `answers` would be empty and the representation inside the write.
#[test]
fn a_document_answer_is_completed_after_the_write_lease() {
    let app = crate::build_app_of(&edition_community::EDITION, Some(":memory:")).expect("app");
    let conn = app.open_in_memory().expect("db");
    let state = crate::AppState::new(app, conn);
    let (app, sv) = (state.app(), state.services());
    let caller = Caller::local();
    let call = |method: &str, params: Value| -> Value {
        let text = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let mut h = handle_message_as(app, sv, &text.to_string(), &caller);
        h.complete_answers(app, sv);
        let response = h.output.response.expect("a response");
        assert!(response.get("error").is_none(), "{method}: {response:#}");
        response["result"].clone()
    };
    let org = call(
        "catalog.save",
        json!({"type": "organization", "item": {"name": "ТОВ «Відповідь»", "data": {
            "edrpou": "14360570", "vatPayer": false, "taxSystem": "GENERAL"}}}),
    )["id"]
        .clone();
    let landlord = call(
        "catalog.save",
        json!({"type": "counterparty", "item": {"name": "ТОВ «Орендодавець»",
               "data": {"kind": "LEGAL", "edrpou": "43000009"}}}),
    )["id"]
        .clone();
    let doc = json!({"type": "manual_operation", "org": org, "date": "2026-03-20", "header": {},
        "comment": "Відповідь після зняття оренди",
        "tables": {"entries": [{"dr": "92", "cr": "685", "crSub1": landlord, "amount": "10.00"}]}});
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let lease = rt
        .block_on(
            sv.pool
                .lease(crate::auth::SINGLE_BASE, crate::pool::Route::Write),
        )
        .expect("the write lease");
    let text = json!({"jsonrpc": "2.0", "id": 7, "method": "doc.save",
        "params": {"doc": doc, "post": true}})
    .to_string();
    let mut h = {
        let _held = crate::pool::enter(Some(lease), crate::pool::Route::Write);
        let presented = Presented::of(sv, &caller);
        handle_parsed_as(app, sv, parse(&text), &caller, &presented)
    };
    let stand_in = h.output.response.clone().expect("a response");
    assert_eq!(
        h.answers.len(),
        1,
        "the answer waits for the end of the lease: {stand_in:#}"
    );
    assert!(
        // `doc.save` is a command: its receipt waits for `respond` on a reader
        stand_in["result"].get("$receipt").is_some(),
        "{stand_in:#}"
    );
    h.complete_answers(app, sv);
    assert!(h.answers.is_empty());
    let response = h.output.response.expect("a response");
    assert_eq!(response["id"], 7, "{response:#}");
    let saved = &response["result"];
    assert!(saved.get("$receipt").is_none(), "{response:#}");
    assert_eq!(saved["status"], "POSTED", "{response:#}");
    assert!(
        saved["typeLabel"].as_str().is_some_and(|t| !t.is_empty()),
        "{response:#}"
    );
    assert!(saved.get("availableActions").is_some(), "{response:#}");
}

/// Two requests of a batch with one `id` (a client's mistake that JSON-RPC does not forbid) each get
/// their own whole answer: the later answer finds its place by the order of the message, not by the
/// `id`, so neither gets the other's document or the server's inner receipt. A notification between
/// them has no place in the response.
#[test]
fn two_requests_of_one_id_each_get_their_own_answer() {
    let app = crate::build_app_of(&edition_community::EDITION, Some(":memory:")).expect("app");
    let conn = app.open_in_memory().expect("db");
    let state = crate::AppState::new(app, conn);
    let (app, sv) = (state.app(), state.services());
    let caller = Caller::local();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    // As the dispatcher does: the message under the write lease, its answers after it.
    let answered = |message: Value| -> (Value, usize) {
        let lease = rt
            .block_on(
                sv.pool
                    .lease(crate::auth::SINGLE_BASE, crate::pool::Route::Write),
            )
            .expect("the write lease");
        let mut h = {
            let _held = crate::pool::enter(Some(lease), crate::pool::Route::Write);
            let presented = Presented::of(sv, &caller);
            handle_parsed_as(app, sv, parse(&message.to_string()), &caller, &presented)
        };
        let later = h.answers.len();
        h.complete_answers(app, sv);
        (h.output.response.expect("a response"), later)
    };
    let save = |id: Value, method: &str, params: Value| json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
    let created = |kind: &str, name: &str, data: Value| -> Value {
        let item = json!({"type": kind, "item": {"name": name, "data": data}});
        let (response, _) = answered(save(json!(1), "catalog.save", item));
        assert!(response.get("error").is_none(), "{response:#}");
        response["result"]["id"].clone()
    };
    let org = created(
        "organization",
        "ТОВ «Пакет»",
        json!({"edrpou": "14360570", "vatPayer": false, "taxSystem": "GENERAL"}),
    );
    let landlord = created(
        "counterparty",
        "ТОВ «Орендодавець»",
        json!({"kind": "LEGAL", "edrpou": "43000009"}),
    );
    let entry = |comment: &str| {
        json!({"doc": {"type": "manual_operation", "org": org, "date": "2026-03-20",
            "header": {}, "comment": comment, "tables": {"entries": [
                {"dr": "92", "cr": "685", "crSub1": landlord, "amount": "10.00"}]}}})
    };
    let mut told = save(json!(0), "doc.save", entry("сповіщення"));
    if let Some(request) = told.as_object_mut() {
        request.remove("id");
    }

    let (response, later) = answered(json!([
        save(json!(7), "doc.save", entry("перший")),
        told,
        save(json!(7), "doc.save", entry("другий")),
    ]));

    assert_eq!(later, 3, "every answer waits for the end of its lease");
    let answers = response.as_array().expect("a batch");
    assert_eq!(answers.len(), 2, "{response:#}");
    for (answer, comment) in answers.iter().zip(["перший", "другий"]) {
        assert_eq!(answer["id"], 7, "{response:#}");
        assert_eq!(answer["result"]["comment"], comment, "{response:#}");
        assert!(answer["result"].get("$receipt").is_none(), "{response:#}");
        assert!(
            answer["result"].get("availableActions").is_some(),
            "{response:#}"
        );
    }
}

/// The error of a call with a secret param never shows the value, matched by param path: the
/// field's message quotes only the field name, whatever the value; the value's text elsewhere
/// in the error, quoted or whole, is `***`; the result and a response without secrets are not
/// touched.
#[test]
fn the_error_of_a_call_never_shows_its_secret_params() {
    let hidden = |value: Value| {
        let request = rpc_kit::Message::from_value(
            json!({"jsonrpc": "2.0", "id": 1, "method": "auth.login", "params": {"password": value}}),
        )
        .unwrap();
        let rpc_kit::Item::Request(r) = &request.items()[0] else {
            panic!("a request");
        };
        let app = crate::build_app_of(&crate::Edition::BARE, Some(":memory:")).expect("app");
        let conn = app.open_in_memory().expect("db");
        let state = crate::AppState::new(app, conn);
        secret_values(state.app(), state.services(), r)
    };
    // A string, a string with leading and trailing spaces, a number, an object: a message
    // quotes each as its own text, and the field's message quotes none of them.
    for (value, quoted) in [
        (json!("вигаданий-пароль"), "вигаданий-пароль".to_string()),
        (
            json!("  вигаданий-пароль  "),
            "вигаданий-пароль".to_string(),
        ),
        (json!(123_456_789), "123456789".to_string()),
        (
            json!({"a": "вигаданий-пароль"}),
            json!({"a": "вигаданий-пароль"}).to_string(),
        ),
    ] {
        let h = hidden(value.clone());
        assert_eq!(h.paths, ["password"]);
        let own = format!("Поле «Пароль»: недопустиме значення «{quoted}» (допустимі: «a»)");
        let mut error = json!({"jsonrpc": "2.0", "id": 1, "error": {"code": 1001,
            "message": own,
            "data": {"messages": [{"field": "password", "message": own},
                                  {"field": "x", "message": format!("«{quoted}» — ні")},
                                  {"field": "y", "value": quoted}]}}});
        hide_secrets(&mut error, &h);
        let text = error.to_string();
        assert!(!text.contains("вигаданий-пароль"), "{value}: {text}");
        assert!(!text.contains("123456789"), "{value}: {text}");
        assert_eq!(
            error["error"]["data"]["messages"][0]["message"],
            "Поле «Пароль»: недопустиме значення «***» (допустимі: «***»)",
            "{value}"
        );
        assert_eq!(
            error["error"]["message"],
            error["error"]["data"]["messages"][0]["message"]
        );
        assert_eq!(
            error["error"]["data"]["messages"][1]["message"],
            "«***» — ні"
        );
        assert_eq!(error["error"]["data"]["messages"][2]["value"], "***");
        // A result keeps what it has.
        let mut result = json!({"jsonrpc": "2.0", "id": 1, "result": {"name": "вигаданий-пароль"}});
        let before = result.clone();
        hide_secrets(&mut result, &h);
        assert_eq!(result, before);
    }
    // A field in a list of objects is the path without its indexes.
    let h = Hidden {
        paths: vec!["rows.password".into()],
        texts: Vec::new(),
    };
    let mut error = json!({"error": {"message": "x", "data": {"messages": [
        {"field": "rows[2].password", "message": "Рядок 3: «Пароль» — «щось»"}]}}});
    hide_secrets(&mut error, &h);
    assert_eq!(
        error["error"]["data"]["messages"][0]["message"],
        "Рядок 3: «Пароль» — «***»"
    );
    // With nothing to hide, nothing changes.
    let mut plain = json!({"error": {"message": "«x»"}});
    hide_secrets(&mut plain, &Hidden::default());
    assert_eq!(plain["error"]["message"], "«x»");
}

/// When a call's thread fails, each request with an `id` gets −32603 `INTERNAL` with its own
/// `id`, a notification gets nothing, and what the envelope rejects gets its own answer; a
/// message the thread could not even read gets one error with `id: null`.
#[test]
fn a_failed_thread_answers_each_request_with_its_id() {
    let app = crate::build_app_of(&crate::Edition::BARE, Some(":memory:")).expect("app");
    let conn = app.open_in_memory().expect("db");
    let state = crate::AppState::new(app, conn);
    let (app, sv) = (state.app(), state.services());
    let internal = |id: Value| json!({"jsonrpc": "2.0", "error": {"code": -32603, "message": "Внутрішня помилка: потік упав", "data": {"kind": "INTERNAL"}}, "id": id});
    let one = parse(r#"{"jsonrpc":"2.0","method":"system.info.get","id":"a"}"#);
    assert_eq!(
        Fallback::of(app, sv, one.as_ref())
            .internal("потік упав")
            .response,
        Some(internal(json!("a")))
    );
    let batch = parse(
        r#"[{"jsonrpc":"2.0","method":"system.info.get","id":1},
            {"jsonrpc":"2.0","method":"system.info.get"},
            7,
            {"jsonrpc":"2.0","method":"nope.x","params":[1],"id":2},
            {"jsonrpc":"2.0","method":"system.info.get","params":[1],"id":3}]"#,
    );
    let out = Fallback::of(app, sv, batch.as_ref()).internal("потік упав");
    assert_eq!(
        out.response,
        Some(json!([
            internal(json!(1)),
            {"jsonrpc": "2.0", "error": {"code": -32600, "message": "Некоректний запит JSON-RPC"}, "id": null},
            {"jsonrpc": "2.0", "error": {"code": -32601, "message": "Метод «nope.x» не знайдено", "data": {"kind": "METHOD_NOT_FOUND"}}, "id": 2},
            {"jsonrpc": "2.0", "error": {"code": -32602, "message": "Некоректні параметри: параметри мають бути об'єктом з іменованими полями", "data": {"kind": "INVALID_PARAMS"}}, "id": 3},
        ]))
    );
    assert!(out.changes.is_empty());
    let notifications = parse(r#"[{"jsonrpc":"2.0","method":"system.info.get"}]"#);
    assert_eq!(
        Fallback::of(app, sv, notifications.as_ref())
            .internal("x")
            .response,
        None
    );
    // The parsing thread failed, so nothing is known about the message.
    let unread: Parsed = Err(WireError::internal("потік упав"));
    assert_eq!(
        Fallback::of(app, sv, unread.as_ref())
            .internal("x")
            .response,
        Some(internal(json!(null)))
    );
    // The same lookup as for a call: a message rejected as a whole answers the envelope's
    // rejections the same way.
    let refused = refused(
        app,
        sv,
        batch.as_ref(),
        &Error::busy(engine::error::BusyKind::Busy),
    );
    let items = refused.response.expect("answers");
    assert_eq!(items[0]["error"]["code"], 1009);
    assert_eq!(items[2]["error"]["code"], -32601);
    assert_eq!(items[3]["error"]["code"], -32602);
}

/// `ledgerd serve --db` with one database and Анна logged in (with a password): the state and
/// her token.
fn served_with_anna() -> (crate::AppState, String) {
    let app = crate::build_app_of(&crate::Edition::BARE, Some(":memory:")).expect("app");
    let conn = app.open_in_memory().expect("db");
    let state = crate::AppState::new(app, conn);
    let token = logged_in(&state, "Анна Коваль", None);
    (state, token)
}

/// Logs in a new user of the single database (`roles`: `None` for «Адміністратор») and returns
/// her token.
fn logged_in(state: &crate::AppState, name: &str, roles: Option<Vec<String>>) -> String {
    let roles = roles.unwrap_or_else(|| vec!["administrator".into()]);
    let params = json!({"name": name, "password": "пароль-анни-1", "roles": roles});
    let made = state.dispatch_blocking(
        &json!({"jsonrpc": "2.0", "id": 1, "method": "user.create", "params": params}).to_string(),
        &Caller::local(),
    );
    let id = made.response.expect("answer")["result"]["id"]
        .as_str()
        .expect("a user")
        .to_string();
    let login = state.dispatch_blocking(
        &json!({"jsonrpc": "2.0", "id": 1, "method": "auth.login",
                "params": {"baseId": SINGLE_BASE, "userId": id, "password": "пароль-анни-1"}})
        .to_string(),
        &Caller::local(),
    );
    login.response.expect("answer")["result"]["token"]
        .as_str()
        .unwrap_or_else(|| panic!("a login"))
        .to_string()
}

fn call_as(state: &crate::AppState, token: &str, method: &str, params: Value) -> Value {
    state
        .dispatch_blocking(
            &json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string(),
            &Caller {
                token: Some(token.to_string()),
                ..Caller::local()
            },
        )
        .response
        .expect("an answer")
}

fn delegated(state: &crate::AppState, token: &str, access: &str) -> String {
    call_as(
        state,
        token,
        "session.agentToken.create",
        json!({"access": access, "label": "helper"}),
    )["result"]["token"]
        .as_str()
        .unwrap_or_else(|| panic!("a delegated token"))
        .to_string()
}

/// What [`plan_probe`] returns: the tokens with their levels, the user's session, the method
/// names.
type PlanProbe = (
    Vec<(Presented, Option<TokenAccess>)>,
    Presented,
    Vec<String>,
);

/// The tokens of Анна as the plan sees them, with their levels: a delegated `READ`, a delegated
/// `WRITE`, a stored `READ` whose level was read from its row, and the same one unread. Also
/// her own session and the names of every method in both registries plus a made-up one.
fn plan_probe(state: &crate::AppState, anna: &str) -> PlanProbe {
    let (app, sv) = (state.app(), state.services());
    let read = delegated(state, anna, "READ");
    let write = delegated(state, anna, "WRITE");
    let stored = call_as(
        state,
        anna,
        "user.agentToken.create",
        json!({"label": "тест", "access": "READ"}),
    )["result"]["token"]
        .as_str()
        .unwrap_or_else(|| panic!("a stored token"))
        .to_string();
    let caller_of = |t: &str| Caller {
        token: Some(t.to_string()),
        ..Caller::local()
    };
    let presented = |t: &str| Presented::of(sv, &caller_of(t));
    // The stored token as a writing message's plan sees it, with its level read from its row;
    // and unread, as a read-only message leaves it.
    let stored_read = with_stored_level(app, sv, &caller_of(&stored), presented(&stored));
    let tokens = vec![
        (presented(&read), Some(TokenAccess::Read)),
        (presented(&write), Some(TokenAccess::Write)),
        (stored_read, Some(TokenAccess::Read)),
        (presented(&stored), None),
    ];
    let mut names: Vec<String> = app.rpc_methods().map(|m| m.name().to_string()).collect();
    names.extend(usecases::methods().map(|m| m.name().to_string()));
    names.push("made.up".into());
    (tokens, presented(anna), names)
}

/// With `dryRun: true`, a `READ` token is let through only for a dry run of a method on the
/// closed list (`x-dryRun: READ`), which then keeps its own route, the write queue, like any
/// dry run; every other route is the same as without `dryRun`. A `dryRun` other than the
/// boolean `true` is no dry run.
#[test]
fn a_dry_run_of_reading_is_a_write_of_the_plan_only_for_the_closed_list() {
    use engine::platform::api::access::engine_method;
    use engine::usecase::{AgentPolicy, Effect};
    let (state, anna) = served_with_anna();
    let (app, sv) = (state.app(), state.services());
    let (tokens, person, names) = plan_probe(&state, &anna);
    let mut open_to_reading = Vec::new();
    for name in &names {
        let (own, _) = route_of(app, usecases::Methods::PROGRAM, name, sv.is_app_mode());
        let message = parse(
            &json!({"jsonrpc": "2.0", "id": 1, "method": name, "params": {"dryRun": true}})
                .to_string(),
        );
        let route = |p: &Presented| plan(app, sv, message.as_ref(), p).route;
        assert_eq!(route(&person), own, "{name}: a person, dryRun");
        let found = usecases::Methods::PROGRAM
            .find(app, name, sv.is_app_mode())
            .map(|m| (m.ext().effect, m.ext().agent, false))
            .or_else(|| {
                engine_method(app, name).map(|(effect, agent)| {
                    let marked = app
                        .rpc_method(name)
                        .is_some_and(|m| m.ext().read_token_dry_run());
                    (effect, agent, marked)
                })
            });
        for (p, level) in &tokens {
            let refused = match found {
                None => true,
                Some((effect, agent, marked)) => {
                    agent == AgentPolicy::Never
                        || matches!(effect, Effect::Access | Effect::Admin | Effect::External)
                        || (*level == Some(TokenAccess::Read)
                            && effect != Effect::None
                            && !(marked && matches!(effect, Effect::Data | Effect::Ledger)))
                }
            };
            let expected = if refused { Route::Read } else { own };
            assert_eq!(route(p), expected, "{name} {level:?} dryRun");
            if *level == Some(TokenAccess::Read)
                && !refused
                && found.is_some_and(|(effect, ..)| effect != Effect::None)
            {
                assert_eq!(
                    route(p),
                    Route::Write,
                    "{name}: a dry run waits for the queue"
                );
                open_to_reading.push(name.clone());
            }
        }
    }
    open_to_reading.sort();
    open_to_reading.dedup();
    assert_eq!(open_to_reading, ["doc.post", "doc.save"]);
    // A `dryRun` other than the boolean `true` is no dry run: a `READ` token is rejected as
    // without it.
    for value in [json!(false), json!("true"), json!(1)] {
        let message = parse(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "doc.save",
                    "params": {"dryRun": value}})
            .to_string(),
        );
        assert_eq!(
            plan(app, sv, message.as_ref(), &tokens[0].0).route,
            Route::Read,
            "{value}"
        );
    }
}

/// For every method of both registries and a made-up one, under a delegated `READ`, a delegated
/// `WRITE` and a stored token, the plan's route is a read exactly when the method reads or the
/// token is rejected for it: a method in no registry, `AgentPolicy::Never`, `ADMIN` /
/// `EXTERNAL`, `READ` on a write (for the delegated token, and for the stored one once its row
/// has given the level: the equivalence is then exact) or an unknown param. A person's route is
/// the method's own.
#[test]
fn a_refusal_of_the_token_never_waits_for_the_write_queue() {
    use engine::platform::api::access::engine_method;
    use engine::usecase::{AgentPolicy, Effect};
    let (state, anna) = served_with_anna();
    let (app, sv) = (state.app(), state.services());
    let (tokens, person, names) = plan_probe(&state, &anna);
    assert!(matches!(tokens[0].0, Presented::Delegated { .. }));
    assert!(tokens[0].0.refusal().is_none());
    assert!(matches!(
        tokens[2].0,
        Presented::Stored {
            level: Some(TokenAccess::Read),
            ..
        }
    ));
    assert!(matches!(tokens[3].0, Presented::Stored { level: None, .. }));
    let mut refused_writes = 0;
    for name in &names {
        let (own, _) = route_of(app, usecases::Methods::PROGRAM, name, sv.is_app_mode());
        let message =
            parse(&json!({"jsonrpc": "2.0", "id": 1, "method": name, "params": {}}).to_string());
        let route = |p: &Presented| plan(app, sv, message.as_ref(), p).route;
        assert_eq!(route(&person), own, "{name}: a person");
        // What the dispatcher answers an agent, read from the description of the method.
        let found = usecases::Methods::PROGRAM
            .find(app, name, sv.is_app_mode())
            .map(|m| (m.ext().effect, m.ext().agent))
            .or_else(|| engine_method(app, name));
        for (p, level) in &tokens {
            let refused = match found {
                None => true,
                Some((effect, agent)) => {
                    agent == AgentPolicy::Never
                        || matches!(effect, Effect::Access | Effect::Admin | Effect::External)
                        || (*level == Some(TokenAccess::Read) && effect != Effect::None)
                }
            };
            let expected = if refused { Route::Read } else { own };
            assert_eq!(route(p), expected, "{name} {level:?}");
            if refused && own != Route::Read {
                refused_writes += 1;
            }
        }
    }
    assert!(refused_writes > 100, "{refused_writes}");
    // An unknown param: every agent token is rejected, whatever its level.
    let bogus = parse(
        &json!({"jsonrpc": "2.0", "id": 1, "method": "catalog.save", "params": {"bogus": 1}})
            .to_string(),
    );
    for (p, _) in &tokens {
        assert_eq!(plan(app, sv, bogus.as_ref(), p).route, Route::Read);
    }
    assert_eq!(plan(app, sv, bogus.as_ref(), &person).route, Route::Write);
    // A batch is a write when one write of it is not refused.
    let batch = parse(
        &json!([
            {"jsonrpc": "2.0", "id": 1, "method": "catalog.save", "params": {"type": "x"}},
            {"jsonrpc": "2.0", "id": 2, "method": "user.create", "params": {}}
        ])
        .to_string(),
    );
    assert_eq!(
        plan(app, sv, batch.as_ref(), &tokens[0].0).route,
        Route::Read
    );
    assert_eq!(
        plan(app, sv, batch.as_ref(), &tokens[1].0).route,
        Route::Write
    );
    // A writing batch never holds the writer across all its elements; a read-only batch holds
    // one read connection for all of them, not one per request
    let saves = parse(
        &json!([
            {"jsonrpc": "2.0", "id": 1, "method": "catalog.save", "params": {"type": "x"}},
            {"jsonrpc": "2.0", "id": 2, "method": "catalog.save", "params": {"type": "y"}}
        ])
        .to_string(),
    );
    let (read, write) = (
        plan(app, sv, saves.as_ref(), &tokens[0].0),
        plan(app, sv, saves.as_ref(), &tokens[1].0),
    );
    assert_eq!(
        (read.route, read.writes, read.lease),
        (Route::Read, 0, true)
    );
    assert_eq!(
        (write.route, write.writes, write.lease),
        (Route::Write, 2, false)
    );
}

/// Whom the trial run limits apply to and what they count. A delegated token is keyed by the
/// login session it names (two tokens of one session share one key, with its user and label for
/// the log), a stored token by its id (read-only unless its level is known to be `WRITE`, also
/// when its row was not read before the plan: the strict side); a person and no token are not
/// limited. Every trial run counts (a dry run, a trial method); a read and a write without
/// `dryRun` count nothing. The key holds no token secret. Trial run messages run one at a time:
/// while one's ticket lives, the next gets 1009; exceeding the count gives 1009 too.
#[test]
fn the_bounds_of_the_trial_runs_are_of_the_session_of_a_key() {
    let (state, anna) = served_with_anna();
    let (app, sv) = (state.app(), state.services());
    let caller_of = |t: &str| Caller {
        token: Some(t.to_string()),
        ..Caller::local()
    };
    let owner = |t: &str| dry_run_owner(&Presented::of(sv, &caller_of(t)), &caller_of(t));
    let read = delegated(&state, &anna, "READ");
    let again = call_as(
        &state,
        &anna,
        "session.agentToken.create",
        json!({"access": "READ", "label": "helper", "ttlSeconds": 120}),
    )["result"]["token"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    assert_ne!(read, again);
    let session = owner(&read).unwrap_or_else(|| panic!("an owner"));
    assert_eq!(session.base, SINGLE_BASE);
    assert!(session.key.starts_with("delegated/"), "{session:?}");
    assert_eq!(session.label.as_deref(), Some("helper"));
    assert!(session.user.is_some());
    assert!(session.reading);
    assert_eq!(owner(&again), Some(session.clone()), "one session");
    let writing = owner(&delegated(&state, &anna, "WRITE")).unwrap_or_else(|| panic!("an owner"));
    assert!(!writing.reading);
    // A write token of the same login session shares the session's count: an agent does not get
    // a second budget by asking for the other level.
    assert_eq!(writing.key, session.key, "one session, one count");
    assert_eq!(owner(&anna), None, "a person");
    let stored = call_as(
        &state,
        &anna,
        "user.agentToken.create",
        json!({"label": "тест", "access": "READ"}),
    )["result"]["token"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let (id, secret) = engine::users::parse_agent_token(&stored).unwrap_or_default();
    let unread = owner(&stored).unwrap_or_else(|| panic!("an owner of an unread level"));
    assert_eq!(unread.key, format!("stored/{id}"));
    assert!(!unread.key.contains(secret), "no secret in the key");
    let write_level = Presented::Stored {
        base: SINGLE_BASE.into(),
        level: Some(TokenAccess::Write),
    };
    assert!(
        dry_run_owner(&write_level, &caller_of(&stored)).is_some_and(|o| !o.reading),
        "a stored token of writing"
    );
    assert_eq!(dry_run_owner(&Presented::Absent, &Caller::local()), None);
    takes_the_trial_runs(app, sv, &read, &anna);
}

/// The second half of [`the_bounds_of_the_trial_runs_are_of_the_session_of_a_key`]: what a
/// message from the read-only token `read` takes from the limits, and that the user `anna`
/// takes nothing.
fn takes_the_trial_runs(app: &App, sv: &Services, read: &str, anna: &str) {
    let caller_of = |t: &str| Caller {
        token: Some(t.to_string()),
        ..Caller::local()
    };
    // What is taken: a trial run (a dry run, a trial method).
    let message = parse(
        &json!({"jsonrpc": "2.0", "id": 1, "method": "doc.save", "params": {"dryRun": true}})
            .to_string(),
    );
    for other in [
        json!({"jsonrpc": "2.0", "id": 3, "method": "doc.save", "params": {}}),
        json!({"jsonrpc": "2.0", "id": 6, "method": "doc.save", "params": {"dryRun": "true"}}),
    ] {
        let m = parse(&other.to_string());
        assert!(
            limit_dry_runs(
                app,
                sv,
                m.as_ref(),
                &Presented::of(sv, &caller_of(read)),
                &caller_of(read),
                1
            )
            .is_ok_and(|t| t.is_none()),
            "{other}"
        );
    }
    sv.dry_runs.set_per_minute(1);
    let presented = Presented::of(sv, &caller_of(read));
    let limit = || limit_dry_runs(app, sv, message.as_ref(), &presented, &caller_of(read), 1);
    let ticket = limit()
        .unwrap_or_else(|e| panic!("{e:?}"))
        .unwrap_or_else(|| panic!("a ticket"));
    // one at a time
    let e = limit().err().unwrap_or_else(|| panic!("one at a time"));
    assert_eq!(e.code(), 1009);
    assert!(e.message().contains("ще виконується"), "{}", e.message());
    drop(ticket);
    // The message's single dry run uses up the count of 1.
    let e = limit()
        .err()
        .unwrap_or_else(|| panic!("the bound of 1 is taken"));
    assert_eq!(e.code(), 1009);
    assert!(
        e.message().contains("не більше 1 за хвилину"),
        "{}",
        e.message()
    );
    // A person's message is never bounded.
    let person = Presented::of(sv, &caller_of(anna));
    assert!(
        limit_dry_runs(app, sv, message.as_ref(), &person, &caller_of(anna), 1)
            .is_ok_and(|t| t.is_none())
    );
    // A trial method is a trial run too: the bound of 1 of the key is taken.
    let trial = parse(
        &json!({"jsonrpc": "2.0", "id": 1, "method": "closing.month.preview", "params": {}})
            .to_string(),
    );
    assert!(
        limit_dry_runs(app, sv, trial.as_ref(), &presented, &caller_of(read), 1).is_err(),
        "counted"
    );
    // a read: nothing taken
    let reads =
        parse(&json!({"jsonrpc": "2.0", "id": 1, "method": "doc.list", "params": {}}).to_string());
    assert!(
        limit_dry_runs(app, sv, reads.as_ref(), &presented, &caller_of(read), 1)
            .is_ok_and(|t| t.is_none())
    );
}

/// A read-only token's dry run must be a message by itself: next to another dry run or a read
/// it is 1001 on `dryRun`, before any counting; alone it passes.
#[test]
fn a_dry_run_of_reading_is_a_message_of_its_own() {
    let (state, anna) = served_with_anna();
    let (app, sv) = (state.app(), state.services());
    let read = delegated(&state, &anna, "READ");
    let caller_of = |t: &str| Caller {
        token: Some(t.to_string()),
        ..Caller::local()
    };
    let presented = Presented::of(sv, &caller_of(&read));
    let dry = json!({"jsonrpc": "2.0", "id": 1, "method": "doc.save", "params": {"dryRun": true}});
    for beside in [
        json!({"jsonrpc": "2.0", "id": 7, "method": "doc.post", "params": {"dryRun": true}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "doc.list", "params": {}}),
    ] {
        let batch = parse(&json!([dry, beside]).to_string());
        let e = limit_dry_runs(app, sv, batch.as_ref(), &presented, &caller_of(&read), 1)
            .err()
            .unwrap_or_else(|| panic!("not alone: {beside}"));
        assert_eq!(e.code(), 1001);
        let wire = rpc_kit::failure(Id::null(), &e);
        let m = &wire["error"]["data"]["messages"][0];
        assert_eq!(m["field"], "dryRun", "{wire}");
        assert_eq!(m["code"], "TOO_MANY_ITEMS", "{wire}");
        assert!(
            m["message"]
                .as_str()
                .is_some_and(|t| t.contains("надсилають окремим запитом") && t.contains("їх 2")),
            "{wire}"
        );
    }
    let alone = parse(&dry.to_string());
    assert!(
        limit_dry_runs(app, sv, alone.as_ref(), &presented, &caller_of(&read), 1)
            .is_ok_and(|t| t.is_some())
    );
}

/// Only a method of the row `DesktopOnly` (`server.shutdown`) stops the
/// server; the flag set by any other use case is not obeyed.
#[test]
fn only_a_method_of_the_desktop_stops_the_server() {
    let mut stops = Vec::new();
    for m in usecases::methods() {
        if shutdown_of(m, true) {
            stops.push(m.name());
        }
        assert!(!shutdown_of(m, false), "{}", m.name());
    }
    // The `DesktopOnly` rows: the person at this computer; only `server.shutdown` among them
    // asks to stop.
    assert_eq!(
        stops,
        [
            "server.shutdown",
            "server.consent.set",
            "server.updateCheck.set"
        ]
    );
}

/// The paths that are not a whole request. `resolve_caller`, the path of the channel's
/// `ServerGate::open`, rejects a token whose claim was changed without a new tag before opening
/// any database. `Ctx::with_base` runs step 1 again under the database mutex (rights that
/// changed between the dispatcher's check and the use case give `ACCESS_CHANGED`), and a
/// `Delegated` grant without its checked claim is rejected there, not let through.
#[test]
fn every_way_to_a_session_checks_the_seal() {
    let (state, anna) = served_with_anna();
    let (app, sv) = (state.app(), state.services());
    let roles = call_as(&state, &anna, "access.role.list", json!({}));
    let role: String = roles["result"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|r| r["code"].as_str().map(str::to_string))
        .find(|c| c != "administrator")
        .unwrap_or_else(|| panic!("a role but the administrator: {roles}"));
    let oleg = logged_in(&state, "Олег Петренко", Some(vec![role]));
    let t = delegated(&state, &oleg, "READ");
    let (base, rest) = t.split_once('.').unwrap_or_default();
    let mut p = rest.split('~');
    let (_, kid, payload, tag) = (p.next(), p.next(), p.next(), p.next());
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let mut env: Value =
        serde_json::from_slice(&b64.decode(payload.unwrap_or_default()).unwrap_or_default())
            .unwrap_or_default();
    env["v"]["a"] = json!("WRITE");
    let forged = format!(
        "{base}.agd_v2~{}~{}~{}",
        kid.unwrap_or_default(),
        b64.encode(env.to_string()),
        tag.unwrap_or_default()
    );
    let as_caller = |t: &str| Caller {
        token: Some(t.to_string()),
        ..Caller::local()
    };
    let before = sv.pool.acquisitions();
    let e = resolve_caller(app, sv, &as_caller(&forged), true).unwrap_err();
    assert_eq!(e.code(), 1007);
    assert_eq!(sv.pool.acquisitions(), before, "no base for a forged seal");
    // The real token through `Ctx::with_base`, the rights changed in between.
    let caller = as_caller(&t);
    let presented = Presented::of(sv, &caller);
    let info = resolve_caller(app, sv, &caller, false)
        .unwrap_or_else(|e| panic!("{e}"))
        .unwrap_or_else(|| panic!("a session"));
    assert!(info.delegation.is_some());
    let d = Dispatch {
        app,
        sv,
        caller: &caller,
        presented: &presented,
        _sealed: (),
    };
    let ctx = Ctx::for_dispatch(&d, Some(info.clone()), false);
    assert!(ctx.with_base(SINGLE_BASE, |_| Ok(())).is_ok());
    // Other rights of Олег: the administrator.
    let me = call_as(&state, &oleg, "auth.status.get", json!({}));
    let id = me["result"]["session"]["user"]["id"].clone();
    let set = call_as(
        &state,
        &anna,
        "access.userRoles.set",
        json!({"user": id, "roles": ["administrator"]}),
    );
    assert!(set.get("result").is_some(), "{set}");
    let e = ctx.with_base(SINGLE_BASE, |_| Ok(())).unwrap_err();
    assert_eq!(e.data()["reason"], "ACCESS_CHANGED", "{e}");
    // A grant `Delegated` without its claim: refused.
    let mut bare = info;
    bare.delegation = None;
    let ctx = Ctx::for_dispatch(&d, Some(bare), false);
    let e = ctx.with_base(SINGLE_BASE, |_| Ok(())).unwrap_err();
    assert_eq!(e.data()["kind"], "NOT_LOGGED_IN", "{e}");
}

/// The routing of every engine method (the route is a property of the method's type): a read
/// connection exactly for a handler that writes nothing, not even inside a dry run
/// (`EngineExt::runs_on_reader`: a `Query`), and never by the published `read_only`. Every
/// other method goes to the write connection: a `Trial` (`payroll.preview`, `integrity.start`)
/// runs write code on the trial executor, although it publishes `x-effect: NONE`. Form commands
/// that build a draft and store nothing («Заповнити», `doc.new`, `doc.copy`, `doc.recalculate`)
/// are queries and use a reader.
#[test]
fn every_method_that_may_write_goes_to_the_write_connection() {
    let app = crate::build_app_of(&edition_community::EDITION, None).expect("app");
    for m in app.rpc_methods() {
        let (route, server) = route_of(&app, usecases::Methods::PROGRAM, m.name(), true);
        assert!(!server, "{} is a method of the engine", m.name());
        let info = m.ext();
        let expected = if info.runs_on_reader() {
            Route::Read
        } else {
            Route::Write
        };
        assert_eq!(route, expected, "{}", m.name());
        // A reader never runs a handler that writes.
        if route == Route::Read {
            assert!(
                info.read_only && info.effect == Some(Effect::None),
                "{}",
                m.name()
            );
        }
    }
    // Print forms read on a reader (`Receipt::File`): a personal data export is recorded by a
    // short write after the lease, before the file is handed out.
    for print in [
        "print.document",
        "print.report",
        "print.reportXlsx",
        "print.catalogItem",
    ] {
        assert_eq!(
            route_of(&app, usecases::Methods::PROGRAM, print, true).0,
            Route::Read,
            "{print}"
        );
    }
    // The drafts of a form are read on a reader, a trial writes in its dry run on the writer.
    for draft in [
        "doc.new",
        "doc.copy",
        "doc.recalculate",
        "payroll.payrollAccrual.fill",
        "retail.inventory.fill",
    ] {
        assert_eq!(
            route_of(&app, usecases::Methods::PROGRAM, draft, true).0,
            Route::Read,
            "{draft}"
        );
    }
    assert_eq!(
        route_of(&app, usecases::Methods::PROGRAM, "payroll.preview", true).0,
        Route::Write
    );
    // The presence heartbeat is a read: its mark lives in process memory, and nothing is
    // written to the database.
    assert!(app.rpc_method("presence.set").is_some());
    assert_eq!(
        route_of(&app, usecases::Methods::PROGRAM, "presence.set", true).0,
        Route::Read
    );
    // `integrity.start` writes inside its dry run: the write connection
    assert_eq!(
        route_of(&app, usecases::Methods::PROGRAM, "integrity.start", true).0,
        Route::Write
    );
    // A batch with one write is a write.
    assert_eq!(Route::Read.and(Route::Write), Route::Write);
    assert_eq!(Route::Read.and(Route::Read), Route::Read);
    // Server methods have their own flag.
    for m in usecases::methods() {
        if let (route, true) = route_of(&app, usecases::Methods::PROGRAM, m.name(), true) {
            let expected = if m.ext().read_only {
                Route::Read
            } else {
                Route::Write
            };
            assert_eq!(route, expected, "{}", m.name());
        }
    }
}

/// «без сеансу» comes from each method's access, not a list of names: the engine's schema
/// methods (`meta.*`, `api.*`, `rpc.discover`, `system.info.get`) and the server methods that
/// need no session, namely the first ones, those the server administrator password admits
/// without a session (server actions, deleting or resetting a database nobody can sign in to)
/// and a user's first password. A message with a help method waits in the help queue, even a
/// batch that also has a server method: the help index is never built on a login turn.
#[test]
fn a_message_with_the_help_waits_in_the_queue_of_the_help() {
    use usecases::Queue;
    let app = crate::build_app_of(&edition_community::EDITION, None).expect("app");
    for app_mode in [true, false] {
        for (methods, queue) in [
            (&["help.search"][..], Queue::Help),
            (&["help.page.get", "help.page.list"], Queue::Help),
            (&["help.search", "auth.status.get"], Queue::Help),
            (
                &["auth.user.list", "help.page.get", "infobase.list"],
                Queue::Help,
            ),
            (&["auth.status.get"], Queue::Server),
            (&["auth.login", "auth.user.list"], Queue::Server),
            (&[], Queue::Server),
        ] {
            assert_eq!(
                queue_of(&app, usecases::Methods::PROGRAM, methods, app_mode),
                queue,
                "{methods:?}"
            );
        }
    }
}

/// The login screen consists of server methods a user calls without a session. A message
/// without a session waits in the login queue only when it has nothing else: an engine method
/// (the API description), a problem report, a server administrator action or an invalid element
/// sends it to the other queue.
#[test]
fn the_login_screen_has_a_queue_of_its_own() {
    let app = crate::build_app_of(&edition_community::EDITION, Some(":memory:")).expect("app");
    let conn = app.open_in_memory().expect("db");
    let state = crate::AppState::new(app, conn);
    let (app, sv) = (state.app(), state.services());
    // The methods that rewrite a database and forget the live tokens.
    for method in REWRITE_A_BASE {
        assert!(
            usecases::Methods::PROGRAM
                .find(app, method, true)
                .is_some_and(|m| !m.ext().read_only),
            "{method} is a writing method of the server"
        );
    }
    for method in LOGIN_SCREEN {
        assert!(
            usecases::Methods::PROGRAM.find(app, method, true).is_some(),
            "{method} is a method of the server"
        );
        assert!(
            is_public(app, usecases::Methods::PROGRAM, method),
            "{method} needs no session"
        );
    }
    let anonymous = Caller::local();
    let queue = |body: &str| queue_without_session(app, sv, parse(body).as_ref(), &anonymous);
    let call = |m: &str| format!(r#"{{"jsonrpc":"2.0","method":"{m}","id":1}}"#);
    // `serve --db`: the login screen methods this mode has (no `infobase.*` or `server.*`, so
    // no consent and no new version check there)
    let here: Vec<&&str> = LOGIN_SCREEN
        .iter()
        .filter(|m| {
            usecases::Methods::PROGRAM
                .find(app, m, sv.is_app_mode())
                .is_some()
        })
        .collect();
    assert_eq!(
        here,
        [
            &"auth.status.get",
            &"auth.user.list",
            &"auth.login",
            &"auth.password.set"
        ],
        "{here:?}"
    );
    for m in here {
        assert_eq!(queue(&call(m)), QueueWithoutSession::Login, "{m}");
    }
    assert_eq!(queue(&call("infobase.list")), QueueWithoutSession::Rest);
    assert_eq!(
        queue(&format!(
            "[{},{}]",
            call("auth.status.get"),
            call("auth.login")
        )),
        QueueWithoutSession::Login
    );
    for m in [
        "rpc.discover",
        "system.info.get",
        "meta.reports",
        "bug.report",
        "infobase.create",
        "infobase.template.list",
    ] {
        assert_eq!(queue(&call(m)), QueueWithoutSession::Rest, "{m}");
    }
    assert_eq!(
        queue(&format!(
            "[{},{}]",
            call("auth.login"),
            call("rpc.discover")
        )),
        QueueWithoutSession::Rest
    );
    assert_eq!(
        queue(&format!("[{},7]", call("auth.login"))),
        QueueWithoutSession::Rest
    );
    assert_eq!(queue("{не json"), QueueWithoutSession::Rest);
    // A token that gave no session: its requests read the database again, so they take the few
    // turns.
    let stale = Caller {
        token: Some("local.abcdef".into()),
        ..Caller::local()
    };
    assert_eq!(
        queue_without_session(app, sv, parse(&call("auth.login")).as_ref(), &stale),
        QueueWithoutSession::Rest
    );
}

#[test]
fn the_methods_without_a_session_are_named_by_their_access() {
    let app = crate::build_app_of(&edition_community::EDITION, None).expect("app");
    for m in app.rpc_methods() {
        let schema = m.name().starts_with("meta.")
            || m.name().starts_with("api.")
            || matches!(m.name(), "rpc.discover" | "system.info.get");
        assert_eq!(m.ext().access.is_anonymous(), schema, "{}", m.name());
        assert_eq!(
            is_public(&app, usecases::Methods::PROGRAM, m.name()),
            schema,
            "{}",
            m.name()
        );
    }
    let before = [
        "auth.status.get",
        "auth.user.list",
        "auth.login",
        "auth.firstUser.create",
        "infobase.list",
        "infobase.create",
        "infobase.template.list",
        "server.shutdown",
        "bug.report",
        "bug.token.get",
        // The server administrator password instead of a session
        "infobase.delete",
        "infobase.reset",
        "server.network.set",
        "server.adminPassword.set",
        "server.journal.list",
        "bug.token.set",
        "bug.token.reset",
        "auth.password.set",
        // The server's reference data packs.
        "server.referenceData.upload",
        "server.referenceData.applyAll",
        // First-start consent and the new version check: before any database.
        "server.consent.get",
        "server.consent.set",
        "server.updateCheck.get",
        "server.updateCheck.set",
    ];
    for m in usecases::methods() {
        assert_eq!(
            is_public(&app, usecases::Methods::PROGRAM, m.name()),
            before.contains(&m.name()),
            "{}",
            m.name()
        );
    }
}

/// Every method routed to a read connection runs on a database's `query_only` connection
/// without trying to write (called with empty params, which exercises what runs before input
/// validation, and the whole of methods that take no params).
#[test]
fn every_method_routed_to_a_read_connection_runs_there() {
    let app = crate::build_app_of(&edition_community::EDITION, None).expect("app");
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("base.db");
    drop(app.open(&path).expect("base"));
    let mut reader = store::open(&path).expect("reader");
    app.prepare_connection(&mut reader).expect("prepare");
    reader
        .execute_batch("PRAGMA query_only=ON")
        .expect("query_only");
    let mut tried = 0;
    let mut wrote = Vec::new();
    let mut names: Vec<String> = app
        .rpc_methods()
        .filter(|m| route_of(&app, usecases::Methods::PROGRAM, m.name(), true).0 == Route::Read)
        .map(|m| m.name().to_string())
        .collect();
    names.sort();
    for name in names {
        tried += 1;
        if let Err(e) = app.call_as(&mut reader, engine::Actor::system(), &name, json!({})) {
            let text = e.to_string().to_lowercase();
            if text.contains("readonly") || text.contains("read-only") {
                wrote.push(format!("{name}: {e}"));
            }
        }
    }
    assert!(tried > 50, "{tried}");
    assert!(wrote.is_empty(), "these read methods write: {wrote:#?}");
}

/// A server method that rewrites or removes a database file bypasses the connections whose
/// writes clear the memory of live tokens, so it belongs to [`REWRITE_A_BASE`]. Every other
/// writing server method is listed here as one that leaves the database files in place (any
/// rows it writes in a database are seen on the connection). A new writing server method fails
/// this test until it is classified.
#[test]
fn every_writing_method_of_the_server_is_classified_for_the_live_tokens() {
    const KEEPS_THE_FILES: &[&str] = &[
        // A new database, a copy into a new file, a name, the demo document rows, a daily copy,
        // showing the folder.
        "infobase.create",
        "infobase.rename",
        "infobase.copy",
        "infobase.demo.extend",
        "infobase.backup.create",
        "infobase.reveal",
        // The derived tables `drv_*` are rewritten from the books inside the database file, on
        // its write connection.
        "infobase.derived.rebuild",
        // Sessions through `AuthService` and database rows.
        "auth.firstUser.create",
        "auth.login",
        "auth.password.set",
        "auth.logout",
        "session.end",
        // The journal operation for a `WRITE` delegation, a database row.
        "session.agentToken.create",
        // The settings and the outbox of the server, the end of the process.
        "server.shutdown",
        "server.consent.set",
        "server.updateCheck.set",
        "server.network.set",
        "server.adminPassword.set",
        "bug.report",
        "bug.token.set",
        "bug.token.check",
        "bug.token.reset",
        // A reference data pack goes into the packs folder; its sets reach the databases
        // through the upgrade queue, on their write connections.
        "server.referenceData.upload",
        "server.referenceData.applyAll",
        // The address of a service, a database row; the request to it writes nothing.
        "webhook.set",
        "webhook.secret.create",
        "webhook.check",
        "webhook.delivery.run",
        "webhook.action.run",
    ];
    let writing: Vec<&str> = usecases::methods()
        .filter(|m| !m.ext().read_only)
        .map(|m| m.name())
        .collect();
    let unclassified: Vec<&&str> = writing
        .iter()
        .filter(|m| !REWRITE_A_BASE.contains(m) && !KEEPS_THE_FILES.contains(m))
        .collect();
    assert!(
        unclassified.is_empty(),
        "writing methods of the server neither in REWRITE_A_BASE nor in KEEPS_THE_FILES: {unclassified:?}"
    );
    for m in KEEPS_THE_FILES {
        assert!(
            writing.contains(m),
            "{m} is not a writing method of the server"
        );
    }
}

/// A response field that an agent never gets (the table's `HiddenFromAgents` rows, for server
/// and engine methods) is optional in the published result schema and says so, so the API
/// description holds for both a person and an agent; a person still gets every such field.
#[test]
fn a_field_hidden_from_agents_is_optional_in_the_description() {
    let (state, anna) = served_with_anna();
    let doc = call_as(&state, &anna, "rpc.discover", json!({}))["result"].clone();
    let schemas = doc["components"]["schemas"].clone();
    let resolve = |mut s: Value| {
        while let Some(r) = s["$ref"].as_str() {
            let name = r.trim_start_matches("#/components/schemas/").to_string();
            s = schemas[name.as_str()].clone();
        }
        if s["type"] == "array" {
            s = s["items"].clone();
        }
        while let Some(r) = s["$ref"].as_str() {
            let name = r.trim_start_matches("#/components/schemas/").to_string();
            s = schemas[name.as_str()].clone();
        }
        s
    };
    let mut checked = Vec::new();
    for m in doc["methods"].as_array().into_iter().flatten() {
        let name = m["name"].as_str().unwrap_or_default();
        let mut fields: Vec<&str> = features::hidden_from_agents(name).to_vec();
        if let Some(Completion::HiddenFromAgents(more)) = features::completion(name) {
            fields.extend_from_slice(more);
        }
        for field in fields {
            let mut schema = resolve(m["result"]["schema"].clone());
            let path: Vec<&str> = field.split('.').collect();
            let (last, through) = path.split_last().unwrap_or((&"", &[]));
            for step in through {
                schema = resolve(schema["properties"][*step].clone());
            }
            assert!(
                schema["properties"].get(*last).is_some(),
                "{name}: {field} is not in the schema of the result"
            );
            let required = schema["required"].as_array().cloned().unwrap_or_default();
            assert!(
                !required.contains(&json!(last)),
                "{name}: {field} is required, an agent never gets it"
            );
            checked.push(format!("{name} {field}"));
        }
    }
    // The fields checked, and the table is read at all.
    for must in [
        "session.list peer",
        "session.list agent",
        "audit.operation.list items.client",
        "audit.operation.get client",
    ] {
        assert!(checked.iter().any(|c| c == must), "{must}: {checked:?}");
    }
    // A person: the fields are there.
    let rows = call_as(&state, &anna, "session.list", json!({}))["result"].clone();
    assert!(
        rows.as_array().is_some_and(|r| !r.is_empty()
            && r.iter()
                .all(|r| r.get("peer").is_some() && r.get("agent").is_some())),
        "{rows}"
    );
}
