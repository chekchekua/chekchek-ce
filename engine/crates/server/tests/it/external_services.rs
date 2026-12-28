//! The webhook of an external service and the buttons it declares (`webhook.set`,
//! `webhook.action.run`): who may set an address and which one, where the secret does not go, what
//! the service receives and how a wrong, slow or missing answer ends. The service here is a plain
//! HTTP server on this computer: only a test may send there (`Door::to_test_server`).

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener};
use std::time::Duration;

use serde_json::{Value, json};
use server::app_mode::open_state;
use server::paths::Layout;
use server::webhooks::door::Door;
use server::{AppState, AuthMode, Caller, OriginPolicy};

const PORT: u16 = 17380;
const URL: &str = "https://crm.example.com/hook";

/// A database with an organization, its administrator and the service `crm` with a button and a
/// field of the manual operation.
struct Desk {
    state: AppState,
    dir: tempfile::TempDir,
    base: String,
    admin: String,
    service: String,
    org: String,
}

async fn call(state: &AppState, token: &str, method: &str, params: Value) -> Value {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let caller = Caller {
        token: (!token.is_empty()).then(|| token.to_string()),
        ..Caller::local()
    };
    state
        .dispatch_as(body.to_string(), caller)
        .await
        .response
        .expect("a response")
}

impl Desk {
    async fn open() -> Desk {
        let dir = tempfile::Builder::new()
            .prefix("oblik-services-")
            .tempdir()
            .unwrap();
        let state = crate::app_client::with_admin(
            open_state(
                crate::build_app(None).unwrap(),
                Layout::new(dir.path()),
                None,
                OriginPolicy::own_origin(PORT),
                PORT,
            )
            .unwrap(),
        )
        .with_auth(AuthMode::Required);
        let made = call(
            &state,
            "",
            "infobase.create",
            json!({"serverPassword": crate::app_client::ADMIN_PASSWORD, "name": "Сервіси",
                   "template": "empty",
                   "firstUser": {"name": "Анна Коваль", "password": crate::app_client::PASSWORD}}),
        )
        .await;
        let text = |v: &Value| v.as_str().expect("a text").to_string();
        let mut desk = Desk {
            base: text(&made["result"]["id"]),
            admin: text(&made["result"]["token"]),
            state,
            dir,
            service: String::new(),
            org: String::new(),
        };
        let org = desk
            .ok(
                "catalog.save",
                json!({"type": "organization", "item": {"name": "ТОВ «Сервісне»",
                       "data": {"edrpou": "14360570", "vatPayer": false,
                                "taxSystem": "GENERAL"}}}),
            )
            .await;
        desk.org = text(&org["id"]);
        let service = desk
            .ok(
                "ext.service.create",
                json!({"code": "crm", "name": "CRM", "contract": "1.0"}),
            )
            .await;
        desk.service = text(&service["token"]);
        // The token names its database, as that of an agent does.
        let own = format!("{}.agt_", desk.base);
        assert!(desk.service.starts_with(&own), "{}", desk.service);
        let declared = desk
            .as_service(
                "ext.define",
                json!({"targetKind": "DOCUMENT", "target": "manual_operation", "definition": {
                    "fields": [{"code": "deal", "label": "Угода", "kind": {"type": "STRING"}}],
                    "actions": [{"code": "refresh", "label": "Оновити з CRM"}]}}),
            )
            .await;
        assert_eq!(declared["result"]["version"], 1, "{declared:#}");
        desk
    }

    async fn as_admin(&self, method: &str, params: Value) -> Value {
        call(&self.state, &self.admin, method, params).await
    }

    async fn as_service(&self, method: &str, params: Value) -> Value {
        call(&self.state, &self.service, method, params).await
    }

    /// The result of a call of the administrator.
    async fn ok(&self, method: &str, params: Value) -> Value {
        let v = self.as_admin(method, params).await;
        assert!(v.get("error").is_none(), "{method}: {v:#}");
        v["result"].clone()
    }

    async fn refused(&self, method: &str, params: Value) -> Value {
        let v = self.as_admin(method, params).await;
        assert!(v.get("result").is_none(), "{method}: {v:#}");
        v["error"].clone()
    }

    async fn set_webhook(&self) -> String {
        let set = self
            .ok("webhook.set", json!({"service": "crm", "url": URL}))
            .await;
        assert_eq!(set["service"]["webhook"]["url"], URL, "{set:#}");
        set["secret"].as_str().unwrap().to_string()
    }

    /// The button «Оновити з CRM» on a new document.
    fn press(&self) -> Value {
        json!({"service": "crm", "action": "refresh", "doc": {
            "type": "manual_operation", "org": self.org, "date": "2026-03-20",
            "header": {"ext.crm.deal": "17"}, "tables": {}}})
    }

    /// The requests of the server go to `to`.
    fn lead_to(&self, to: SocketAddr, limit: Duration) {
        self.state
            .services()
            .webhooks
            .set_door(Door::to_test_server(to, limit));
    }
}

/// The service: answers one request with `status` and `body` after `wait` and returns what it got.
fn service(
    status: &str,
    body: &str,
    wait: Duration,
) -> (SocketAddr, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let handle = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        s.set_read_timeout(Some(Duration::from_millis(300)))
            .unwrap();
        let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
        while let Ok(n) = s.read(&mut buf) {
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
        }
        std::thread::sleep(wait);
        // The program may have stopped waiting.
        drop(s.write_all(answer.as_bytes()));
        String::from_utf8(got).unwrap()
    });
    (at, handle)
}

const LONG: Duration = Duration::from_secs(20);

fn header<'a>(request: &'a str, name: &str) -> &'a str {
    request
        .lines()
        .find_map(|l| {
            let (n, v) = l.split_once(':')?;
            n.eq_ignore_ascii_case(name).then(|| v.trim())
        })
        .unwrap_or_else(|| panic!("no {name}: {request}"))
}

#[tokio::test]
async fn a_new_token_works_and_ends_the_previous_one() {
    let desk = Desk::open().await;
    let new = desk
        .ok("ext.serviceToken.create", json!({"service": "crm"}))
        .await["token"]
        .as_str()
        .unwrap()
        .to_string();
    let listed = call(&desk.state, &new, "ext.list", json!({})).await;
    assert!(listed.get("error").is_none(), "{listed:#}");
    let old = desk.as_service("ext.list", json!({})).await;
    assert_eq!(old["error"]["code"], 1007, "{old:#}");
}

#[test]
fn the_contract_of_the_services_is_that_of_the_sdk() {
    let v = module_sdk::SDK_VERSION;
    assert_eq!(
        engine::ext::service::CONTRACT,
        (v.major.into(), v.minor.into())
    );
}

#[tokio::test]
async fn the_button_sends_the_signed_document_and_gives_the_values_back() {
    let desk = Desk::open().await;
    let secret = desk.set_webhook().await;
    let (at, seen) = service(
        "200 OK",
        r#"{"message":"Оновлено","patch":{"header":{"ext.crm.deal":"18"}}}"#,
        Duration::ZERO,
    );
    desk.lead_to(at, LONG);

    let answer = desk.ok("webhook.action.run", desk.press()).await;
    assert_eq!(
        answer,
        json!({"message": "Оновлено", "patch": {"header": {"ext.crm.deal": "18"}}})
    );

    let request = seen.join().unwrap();
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    let time: u64 = header(head, server::webhooks::door::TIMESTAMP)
        .parse()
        .unwrap();
    assert_eq!(
        header(head, server::webhooks::door::SIGNATURE),
        server::webhooks::door::sign(&secret, time, body.as_bytes())
    );
    let sent: Value = serde_json::from_str(body).unwrap();
    assert_eq!(sent["kind"], "ACTION");
    assert_eq!(sent["action"], "refresh");
    assert_eq!(sent["user"]["name"], "Анна Коваль");
    assert_eq!(sent["doc"]["header"]["ext.crm.deal"], "17", "{sent:#}");
    // The token of the user and the secret stay in the program.
    for private in [desk.admin.as_str(), desk.service.as_str(), secret.as_str()] {
        assert!(!request.contains(private), "{request}");
    }

    // Nothing was written: the values are the form's until the user saves.
    let docs = desk.ok("doc.list", json!({"org": desk.org})).await;
    assert_eq!(docs["total"], 0, "{docs:#}");
}

#[tokio::test]
async fn a_wrong_a_slow_and_a_missing_answer_are_errors_of_the_button_only() {
    let desk = Desk::open().await;
    desk.set_webhook().await;
    for (status, body, says) in [
        ("500 Internal Server Error", "", "сервіс відповів 500"),
        ("200 OK", r#"{"entries":[]}"#, "відповідь не за контрактом"),
        ("302 Found", "", "перенаправляє"),
    ] {
        let (at, seen) = service(status, body, Duration::ZERO);
        desk.lead_to(at, LONG);
        let e = desk.refused("webhook.action.run", desk.press()).await;
        let text = e["message"].as_str().unwrap();
        assert!(
            text.contains(says) && text.contains("Документ не змінено"),
            "{e:#}"
        );
        drop(seen.join());
    }

    let (at, seen) = service("200 OK", "{}", Duration::from_millis(1_500));
    desk.lead_to(at, Duration::from_millis(600));
    let e = desk.refused("webhook.action.run", desk.press()).await;
    assert!(
        e["message"]
            .as_str()
            .unwrap()
            .contains("не відповів вчасно"),
        "{e:#}"
    );
    drop(seen.join());
}

#[tokio::test]
async fn a_button_runs_only_for_a_declared_action_of_a_working_service() {
    let desk = Desk::open().await;
    // No address yet.
    let e = desk.refused("webhook.action.run", desk.press()).await;
    assert!(
        e["message"].as_str().unwrap().contains("не задано адресу"),
        "{e:#}"
    );

    desk.set_webhook().await;
    let mut other = desk.press();
    other["action"] = json!("delete");
    let e = desk.refused("webhook.action.run", other).await;
    assert_eq!(e["code"], 1001, "{e:#}");

    // The effect EXTERNAL keeps the token of a service out, its own button too.
    let e = desk.as_service("webhook.action.run", desk.press()).await;
    assert_eq!(e["error"]["code"], 1007, "{e:#}");

    let services = desk.ok("ext.service.list", json!({})).await;
    let user = services["items"][0]["user"]["id"].clone();
    desk.ok("user.disable", json!({"id": user})).await;
    let e = desk.refused("webhook.action.run", desk.press()).await;
    assert!(e["message"].as_str().unwrap().contains("вимкнено"), "{e:#}");
}

#[tokio::test]
async fn a_service_that_is_not_registered_is_not_found() {
    let desk = Desk::open().await;
    desk.set_webhook().await;
    for method in [
        "webhook.check",
        "webhook.secret.create",
        "webhook.delivery.run",
    ] {
        let e = desk.refused(method, json!({"service": "erp"})).await;
        assert_eq!(e["code"], 1004, "{method}: {e:#}");
    }
}

#[tokio::test]
async fn an_address_is_public_https_and_set_by_an_administrator() {
    let desk = Desk::open().await;
    for local in [
        "http://crm.example.com/hook",
        "https://127.0.0.1/hook",
        "https://10.0.0.5/hook",
        "https://192.168.1.1/",
        "https://169.254.169.254/latest/meta-data",
        "https://[::1]/hook",
        "https://[::ffff:127.0.0.1]/hook",
        "https://user:pass@crm.example.com/hook",
    ] {
        let e = desk
            .refused("webhook.set", json!({"service": "crm", "url": local}))
            .await;
        assert_eq!(e["code"], 1001, "{local}: {e:#}");
        assert_eq!(e["data"]["messages"][0]["field"], "url", "{local}: {e:#}");
    }

    // A service sends the data of the company nowhere by itself, and neither does an AI agent.
    let own = desk
        .as_service("webhook.set", json!({"service": "crm", "url": URL}))
        .await;
    assert_eq!(own["error"]["code"], 1007, "{own:#}");
    let agent = desk
        .ok(
            "user.agentToken.create",
            json!({"label": "тест", "access": "WRITE"}),
        )
        .await;
    let e = call(
        &desk.state,
        agent["token"].as_str().unwrap(),
        "webhook.set",
        json!({"service": "crm", "url": URL}),
    )
    .await;
    assert_eq!(e["error"]["code"], 1007, "{e:#}");

    let none = desk.ok("ext.service.list", json!({})).await;
    assert!(none["items"][0].get("webhook").is_none(), "{none:#}");
}

#[tokio::test]
async fn the_keys_and_the_secrets_are_shown_once_and_lie_nowhere_in_the_open() {
    let desk = Desk::open().await;
    let first = desk.set_webhook().await;
    // Another address keeps the secret, and the answer does not repeat it.
    let moved = desk
        .ok(
            "webhook.set",
            json!({"service": "crm", "url": "https://new.example.com/"}),
        )
        .await;
    assert!(moved.get("secret").is_none(), "{moved:#}");
    let renewed = desk
        .ok("webhook.secret.create", json!({"service": "crm"}))
        .await;
    let second = renewed["secret"].as_str().unwrap().to_string();
    assert_ne!(first, second);
    let key = desk
        .ok("ext.serviceToken.create", json!({"service": "crm"}))
        .await;
    let key = key["token"].as_str().unwrap().to_string();
    // The key is looked for without the code of the database, as it lies in the database.
    let bare = |token: &str| token.rsplit_once('.').map_or(token, |(_, t)| t).to_string();
    let shown_once = [first, second, bare(&desk.service), bare(&key)];

    // What the methods refuse repeats nothing of it either.
    let mut texts = Vec::new();
    for (method, params) in [
        ("ext.service.create", json!({"code": "crm", "name": "CRM"})),
        ("ext.serviceToken.create", json!({"service": "нема"})),
        (
            "webhook.set",
            json!({"service": "crm", "url": "http://new.example.com/"}),
        ),
        ("webhook.secret.create", json!({"service": "нема"})),
    ] {
        let answer = call(&desk.state, &desk.admin, method, params).await;
        assert!(answer.get("error").is_some(), "{method}: {answer:#}");
        texts.push(answer.to_string());
    }

    let listed = desk.ok("ext.service.list", json!({})).await.to_string();
    let journal = desk
        .ok("audit.operation.list", json!({"limit": 100}))
        .await
        .to_string();
    texts.extend([listed, journal]);
    for text in &texts {
        assert!(!text.contains("\"secret\""), "{text}");
        for secret in &shown_once {
            assert!(!text.contains(secret), "{text}");
        }
    }

    // The files of the database and of the data directory hold no secret as text.
    let mut looked = 0;
    let mut dirs = vec![desk.dir.path().to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let bytes = std::fs::read(&path).unwrap();
            looked += 1;
            for secret in &shown_once {
                assert!(
                    !bytes.windows(secret.len()).any(|w| w == secret.as_bytes()),
                    "{}",
                    path.display()
                );
            }
        }
    }
    assert!(looked > 1, "the database {} was not found", desk.base);

    // Without an address the webhook is off, and the secret goes with it.
    let off = desk.ok("webhook.set", json!({"service": "crm"})).await;
    assert!(
        off.get("secret").is_none() && off["service"].get("webhook").is_none(),
        "{off:#}"
    );
}

/// Only a person with the permission, and only for a service that is on and has an address.
#[tokio::test]
async fn the_controls_of_the_delivery_are_an_administrators() {
    let desk = Desk::open().await;
    let crm = json!({"service": "crm"});
    let methods = [
        "webhook.check",
        "webhook.delivery.run",
        "webhook.secret.create",
    ];
    for method in methods {
        let own = desk.as_service(method, crm.clone()).await;
        assert_eq!(own["error"]["code"], 1007, "{method}: {own:#}");
        let e = desk.refused(method, crm.clone()).await;
        assert_eq!(e["code"], 1006, "{method}: {e:#}");
        assert!(
            e["message"].as_str().unwrap().contains("не задано адресу"),
            "{method}: {e:#}"
        );
        let e = desk.refused(method, json!({"service": "нема"})).await;
        assert_eq!(e["code"], 1001, "{method}: {e:#}");
    }

    desk.set_webhook().await;
    let services = desk.ok("ext.service.list", json!({})).await;
    let user = services["items"][0]["user"]["id"].clone();
    desk.ok("user.disable", json!({"id": user})).await;
    for method in ["webhook.check", "webhook.delivery.run"] {
        let e = desk.refused(method, crm.clone()).await;
        assert!(
            e["message"].as_str().unwrap().contains("вимкнено"),
            "{method}: {e:#}"
        );
    }
}

#[tokio::test]
async fn a_trial_message_is_signed_and_its_answer_is_told_in_words() {
    let desk = Desk::open().await;
    let secret = desk.set_webhook().await;
    let before = desk.ok("ext.service.list", json!({})).await;
    let check = async || desk.ok("webhook.check", json!({"service": "crm"})).await;

    let (at, seen) = service("200 OK", r#"{"message":"Угод: 17"}"#, Duration::ZERO);
    desk.lead_to(at, LONG);
    let answer = check().await;
    assert_eq!(answer["accepted"], true, "{answer:#}");
    assert!(answer["message"].as_str().unwrap().contains("Угод: 17"));
    let request = seen.join().unwrap();
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    let time: u64 = header(head, server::webhooks::door::TIMESTAMP)
        .parse()
        .unwrap();
    assert_eq!(
        header(head, server::webhooks::door::SIGNATURE),
        server::webhooks::door::sign(&secret, time, body.as_bytes())
    );
    let sent: Value = serde_json::from_str(body).unwrap();
    assert_eq!(sent, json!({"kind": "CHECK", "service": "crm"}));

    for (status, says) in [
        ("401 Unauthorized", "звірте секрет"),
        ("500 Internal Server Error", "сервіс відповів 500"),
        ("302 Found", "перенаправляє"),
    ] {
        let (at, seen) = service(status, "", Duration::ZERO);
        desk.lead_to(at, LONG);
        let answer = check().await;
        assert_eq!(answer["accepted"], false, "{answer:#}");
        assert!(
            answer["message"].as_str().unwrap().contains(says),
            "{answer:#}"
        );
        drop(seen.join());
    }
    let after = desk.ok("ext.service.list", json!({})).await;
    assert_eq!(
        after["items"][0]["delivery"], before["items"][0]["delivery"],
        "a trial is no delivery"
    );
}

/// The program itself sends only to the internet: the door of the server refuses this computer.
#[tokio::test]
async fn a_trial_message_goes_by_the_same_door() {
    let desk = Desk::open().await;
    desk.ok(
        "webhook.set",
        json!({"service": "crm", "url": "https://localhost:9/"}),
    )
    .await;
    let answer = desk.ok("webhook.check", json!({"service": "crm"})).await;
    assert_eq!(answer["accepted"], false, "{answer:#}");
    assert!(
        answer["message"]
            .as_str()
            .unwrap()
            .contains("локальну мережу"),
        "{answer:#}"
    );
}

// ---- the events ----

/// The bodies of the requests and their cursors, signed with `secret`.
fn events(request: &str, secret: &str) -> Value {
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    let time: u64 = header(head, server::webhooks::door::TIMESTAMP)
        .parse()
        .unwrap();
    assert_eq!(
        header(head, server::webhooks::door::SIGNATURE),
        server::webhooks::door::sign(secret, time, body.as_bytes())
    );
    let sent: Value = serde_json::from_str(body).unwrap();
    assert_eq!(sent["kind"], "EVENTS");
    assert_eq!(sent["service"], "crm");
    sent
}

fn kinds(sent: &Value) -> Vec<&str> {
    let events = sent["events"].as_array().unwrap();
    events
        .iter()
        .map(|e| e["event"]["kind"].as_str().unwrap())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_events_come_signed_and_a_failed_delivery_is_repeated_with_the_same_cursor() {
    let desk = Desk::open().await;
    let secret = desk.set_webhook().await;
    let (at, seen) = service("500 Internal Server Error", "", Duration::ZERO);
    desk.lead_to(at, LONG);
    let services = desk.state.services();
    services
        .jobs
        .submit(server::webhooks::delivery::Sender::new(
            desk.state.job_server(),
            Duration::from_millis(50),
        ));
    let received = async |seen: std::thread::JoinHandle<String>| {
        tokio::task::spawn_blocking(move || seen.join().unwrap())
            .await
            .unwrap()
    };

    let failed = events(&received(seen).await, &secret);
    assert_eq!(kinds(&failed), ["RESYNC"]);

    // The pause after the first failure is a minute; it begins when the failure is recorded.
    for left in (0..200).rev() {
        let listed = desk.ok("ext.service.list", json!({})).await;
        if !listed["items"][0]["webhook"]["failingSince"].is_null() {
            break;
        }
        assert!(left > 0, "the failure is not recorded: {listed:#}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let waiting = desk.ok("ext.service.list", json!({})).await["items"][0].clone();
    assert_eq!(waiting["delivery"]["state"], "RETRYING", "{waiting:#}");
    let (at, seen) = service("204 No Content", "", Duration::ZERO);
    desk.lead_to(at, LONG);
    // Nobody waits a minute: the administrator starts the delivery at once.
    desk.ok("webhook.delivery.run", json!({"service": "crm"}))
        .await;
    let repeated = events(&received(seen).await, &secret);
    assert_eq!(kinds(&repeated), ["RESYNC"]);
    assert_eq!(
        repeated["events"][0]["cursor"],
        failed["events"][0]["cursor"]
    );
    assert_eq!(repeated["cursor"], failed["cursor"]);

    // What the user does next comes by itself, after the confirmed events.
    let (at, seen) = service("200 OK", "", Duration::ZERO);
    desk.lead_to(at, LONG);
    desk.ok(
        "catalog.save",
        json!({"type": "counterparty", "item": {"name": "ТОВ «Клієнт»", "data": {"kind": "LEGAL"}}}),
    )
    .await;
    let next = events(&received(seen).await, &secret);
    assert_eq!(kinds(&next), ["CATALOG_SAVED"], "{next:#}");
    assert_ne!(next["cursor"], failed["cursor"]);
}

// ---- the restore of a database ----

impl Desk {
    async fn backup(&self) -> Value {
        self.ok("infobase.backup.create", json!({"id": self.base}))
            .await["file"]
            .clone()
    }

    async fn restore(&self, backup: &Value) {
        let params =
            json!({"id": self.base, "backup": backup, "confirm": "Сервіси", "force": true});
        self.ok("infobase.restore", params).await;
    }

    /// The service `crm` as the administrator sees it.
    async fn crm(&self) -> Value {
        self.ok("ext.service.list", json!({})).await["items"][0].clone()
    }

    /// The addresses the program would send events to now.
    fn receivers(&self) -> Vec<String> {
        let app = self.state.app();
        self.state
            .services()
            .with_base_read(app, &self.base, |conn| {
                engine::ReadCtx::new(app, conn).webhook_parcels(engine::Stamp::now(), 100)
            })
            .unwrap()
            .into_iter()
            .filter_map(|p| p.service.webhook)
            .map(|w| w.url)
            .collect()
    }
}

#[tokio::test]
async fn a_restore_keeps_a_working_service_working() {
    let desk = Desk::open().await;
    desk.set_webhook().await;
    let backup = desk.backup().await;
    desk.restore(&backup).await;

    let listed = desk.as_service("ext.list", json!({})).await;
    assert!(listed.get("error").is_none(), "{listed:#}");
    assert_eq!(desk.crm().await["webhook"]["url"], URL);
    assert_eq!(desk.receivers(), [URL]);
}

#[tokio::test]
async fn a_restore_gives_back_no_token_of_a_service_ended_since_the_copy() {
    let desk = Desk::open().await;
    let backup = desk.backup().await;
    desk.ok("ext.serviceToken.create", json!({"service": "crm"}))
        .await;
    desk.restore(&backup).await;
    let old = desk.as_service("ext.list", json!({})).await;
    assert_eq!(old["error"]["code"], 1007, "{old:#}");
}

#[tokio::test]
async fn a_restore_switches_no_service_on_and_gives_back_no_address() {
    let desk = Desk::open().await;
    desk.set_webhook().await;
    let backup = desk.backup().await;

    // Removed since the copy.
    desk.ok("webhook.set", json!({"service": "crm"})).await;
    desk.restore(&backup).await;
    let crm = desk.crm().await;
    assert!(crm.get("webhook").is_none(), "{crm:#}");
    assert!(desk.receivers().is_empty());

    // Replaced since the copy: the events go to the address of today.
    let moved = "https://crm.example.org/new";
    desk.ok("webhook.set", json!({"service": "crm", "url": moved}))
        .await;
    desk.restore(&backup).await;
    assert_eq!(desk.crm().await["webhook"]["url"], moved);
    assert_eq!(desk.receivers(), [moved]);

    // Switched off since the copy.
    let user = desk.crm().await["user"]["id"].clone();
    desk.ok("user.disable", json!({"id": user})).await;
    desk.restore(&backup).await;
    let crm = desk.crm().await;
    assert_eq!(crm["user"]["disabled"], true, "{crm:#}");
    assert!(desk.receivers().is_empty());
}
