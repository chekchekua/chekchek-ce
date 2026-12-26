//! The access check of a server method reads the params before their validation, which turns a
//! number into a text: a param of another type is refused, never passed over as «not given».

use serde_json::{Value, json};
use server::usecases::{ServerAccess, methods};

use crate::without_session::{agent, app_mode, caller, login, one, request};

/// The fields the answer names, with the code of the error.
fn refused(
    state: &server::AppState,
    token: &str,
    method: &str,
    params: Value,
) -> (i64, Vec<String>) {
    let out = state
        .dispatch_blocking(
            &request(1, method, params).to_string(),
            &caller(Some(token)),
        )
        .response
        .expect("a response");
    let e = &out["error"];
    let fields = e["data"]["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["field"].as_str())
        .map(str::to_string)
        .collect();
    (e["code"].as_i64().unwrap_or_default(), fields)
}

/// Every method of a database (`ServerAccess::InBase`) names it in `id`: without it, or with one
/// that is not a text, the call is 1001 on `id` alone, before anything of it runs.
#[test]
fn a_database_named_by_anything_but_a_text_is_refused() {
    let dir = tempfile::tempdir().expect("dir");
    let (state, _, token, _) = app_mode(dir.path());
    let mut seen = 0;
    for m in methods() {
        if !matches!(
            m.ext().access,
            ServerAccess::InBase(..) | ServerAccess::InBaseOrServerAdmin(_)
        ) {
            continue;
        }
        seen += 1;
        for id in [json!(12345), json!(true), json!(["x"]), json!({"a": 1})] {
            assert_eq!(
                refused(&state, &token, m.name(), json!({"id": id})),
                (1001, vec!["id".to_string()]),
                "{} {id}",
                m.name()
            );
        }
        for params in [json!({}), json!({"id": null})] {
            let (code, fields) = refused(&state, &token, m.name(), params);
            assert_eq!(code, 1001, "{}", m.name());
            assert!(
                fields.contains(&"id".to_string()),
                "{}: {fields:?}",
                m.name()
            );
        }
    }
    assert!(seen >= 8, "{seen}");
}

/// An identifier with a character around it that one side of the server trims and the other keeps
/// (U+FEFF is trimmed by the input rules, U+0085 by Rust) names the same object for the access
/// check as for the method: a user without `admin_users` ends no session and revokes no token of
/// another user.
#[test]
fn an_invisible_character_opens_no_session_or_token_of_another_user() {
    let dir = tempfile::tempdir().expect("dir");
    let (state, base, anna, _) = app_mode(dir.path());
    let viewer = one(
        &state,
        Some(&anna),
        "user.create",
        json!({"name": "Олег Петренко", "password": crate::app_client::PASSWORD,
               "roles": ["viewer"]}),
    )["id"]
        .as_str()
        .expect("user")
        .to_string();
    let oleg = login(&state, &base, &viewer);
    agent(&state, &anna);
    let token = one(&state, Some(&anna), "user.agentToken.list", json!({}))["items"][0]["id"]
        .as_str()
        .expect("token")
        .to_string();
    let session = one(&state, Some(&oleg), "session.list", json!({}))
        .as_array()
        .into_iter()
        .flatten()
        .find(|s| s["self"] != true)
        .and_then(|s| s["id"].as_str())
        .expect("the session of Анна")
        .to_string();
    for (method, id) in [
        ("session.end", &session),
        ("user.agentToken.revoke", &token),
    ] {
        for around in ["", " ", "\u{feff}", "\u{85}", "\u{feff}\u{85} "] {
            for named in [
                format!("{around}{id}"),
                format!("{id}{around}"),
                format!("{around}{id}{around}"),
            ] {
                let (code, _) = refused(&state, &oleg, method, json!({"id": named}));
                assert_eq!(code, 1007, "{method} {named:?}");
            }
        }
        // Whose object it is cannot be told, so it takes the permission.
        let unknown = "0192f000-0000-7000-8000-00000000f001";
        let (code, _) = refused(&state, &oleg, method, json!({"id": unknown}));
        assert_eq!(code, 1007, "{method}");
        let (code, _) = refused(&state, &anna, method, json!({"id": unknown}));
        assert_eq!(code, 1004, "{method}");
    }
    let tokens = one(&state, Some(&anna), "user.agentToken.list", json!({}));
    assert!(tokens["items"][0]["revokedAt"].is_null(), "{tokens}");
}
