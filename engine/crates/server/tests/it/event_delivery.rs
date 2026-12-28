//! The events handed to a module of the build by the job of the server (`server::jobs::events`):
//! after a write, by itself, and not again. What a handler may do and how a failure is repeated is
//! in the tests of the engine (`engine/tests/it/events.rs`).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use engine::platform::events::Event;
use serde_json::json;
use server::OriginPolicy;
use server::app_mode::open_state;
use server::jobs::events::EventDelivery;
use server::paths::Layout;

use crate::app_client::{ADMIN_PASSWORD, Client, rpc};

const PORT: u16 = 17381;
const TICK: Duration = Duration::from_millis(50);

type Heard = Arc<Mutex<Vec<Event>>>;

/// A module that writes down what it hears.
struct Listener(Heard);

impl engine::Module for Listener {
    fn manifest(&self) -> engine::Manifest {
        engine::Manifest::new("listener", "listener")
            .applies_to_all("тестова реєстрація")
            .version("0.1.0")
            .summary("Тестовий обробник подій")
            .without_guide("тестовий модуль без методів")
    }

    fn register(&self, m: &mut engine::ModuleBuilder<'_>) {
        let heard = self.0.clone();
        m.on_event(move |_, record| {
            heard.lock().unwrap().push(record.event.clone());
            Ok(())
        });
    }
}

/// What the module heard, once there are `n` events.
async fn heard(all: &Heard, n: usize) -> Vec<Event> {
    for _ in 0..600 {
        let now = all.lock().unwrap().clone();
        if now.len() >= n {
            return now;
        }
        tokio::time::sleep(TICK).await;
    }
    panic!("{n} events did not come: {:?}", all.lock().unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_module_hears_what_a_user_saved() {
    let all = Heard::default();
    let dir = tempfile::Builder::new()
        .prefix("oblik-listener-")
        .tempdir()
        .unwrap();
    let app = crate::app_builder()
        .module(Listener(all.clone()))
        .build()
        .unwrap();
    let c = Client::new(
        open_state(
            app,
            Layout::new(dir.path()),
            None,
            OriginPolicy::own_origin(PORT),
            PORT,
        )
        .unwrap(),
    );
    let created = rpc(
        &c,
        "infobase.create",
        json!({"serverPassword": ADMIN_PASSWORD, "name": "Події", "template": "empty"}),
    )
    .await;
    assert!(created.get("error").is_none(), "{created:#}");

    c.services()
        .jobs
        .submit(EventDelivery::new(c.job_server(), TICK));
    assert_eq!(heard(&all, 1).await, [Event::Resync]);

    let saved = rpc(
        &c,
        "catalog.save",
        json!({"type": "counterparty", "item": {"name": "ТОВ «Клієнт»", "data": {"kind": "LEGAL"}}}),
    )
    .await;
    let id = saved["result"]["id"].as_str().expect("a saved card");
    let events = heard(&all, 2).await;
    assert!(
        matches!(&events[1], Event::CatalogSaved { id: card, .. } if card.to_string() == id),
        "{events:?}"
    );

    // The next looks find nothing new.
    tokio::time::sleep(TICK * 10).await;
    assert_eq!(all.lock().unwrap().len(), 2);
}
