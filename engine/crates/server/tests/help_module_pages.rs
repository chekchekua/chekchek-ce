//! The program serves the help pages a module brings (`ModuleBuilder::help_page`) like the pages of
//! `engine/docs/help/`: in `GET /help/index.json`, by `GET /help/<id>.md` and through the help of
//! the API (`help.page.get`, `help.search` read the catalogue of [`server::help::library`]). This
//! is a separate test binary because the help takes the pages of the application once per process
//! (`server::help::install`): here the Community edition with one more module (the unit tests of
//! `server::help` check «without the module — no page» on the same functions). The guards that
//! read every page of the catalogue are here too: the unit tests of the crate see only the pages
//! of the engine.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test code: a failed step stops the test with its message; the rules guard \
              the production code"
)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use regex::Regex;
use serde_json::Value;
use server::help::library::{Part, outline, pages};
use tower::ServiceExt;

/// An over-ledger module with its own help page.
struct WithHelp;

impl engine::Module for WithHelp {
    fn manifest(&self) -> engine::Manifest {
        engine::Manifest::new("help_probe", "Модуль з довідкою")
            .applies_to_all("тестова реєстрація")
            .version("0.1.0")
            .of_tests()
    }
    fn register(&self, m: &mut engine::ModuleBuilder<'_>) {
        m.help_page(
            "help-probe",
            "План витрат (приклад)",
            "## Призначення\n\nПлан витрат за об'єктами витрат.\n\n\
             ## Як перевірити результат\n\n- план і факт\n\n## Обмеження і спрощення\n\n- приклад\n",
        );
    }
}

/// The Community edition with the module [`WithHelp`], its help pages given to the help.
fn app() -> engine::App {
    // the modules without the server level, after which no module is added
    let mut b =
        server::modules::builder_of(&server::modules::entries_of(&edition_community::EDITION));
    b.add_module(&WithHelp);
    let app = b.build().expect("the application builds");
    server::help::install(&app);
    app
}

async fn get(state: &server::AppState, uri: &str) -> (StatusCode, String) {
    let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
    let resp = server::router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
async fn help_page_of_a_module_is_listed_served_and_found() {
    let app = app();
    let dir = tempfile::tempdir().unwrap();
    let conn = server::open_db(&app, &dir.path().join("help.db")).unwrap();
    let state = server::AppState::new(app, conn);

    let (status, body) = get(&state, "/help/index.json").await;
    assert_eq!(status, StatusCode::OK);
    let index: Value = serde_json::from_str(&body).unwrap();
    let pages = index.as_array().unwrap();
    let probe = pages
        .iter()
        .find(|p| p["id"] == "help-probe")
        .expect("the page of the module is in the index");
    assert_eq!(probe["title"], "План витрат (приклад)");
    assert_eq!(probe["modules"], serde_json::json!(["help_probe"]));
    assert_eq!(probe["status"], "ready");
    // The pages from the files stay.
    assert!(pages.iter().any(|p| p["id"] == "admin"));

    let (status, body) = get(&state, "/help/help-probe.md").await;
    assert_eq!(status, StatusCode::OK);
    let (fm, text) = server::help::parse_page(&body).expect("the front matter of a page");
    assert_eq!(fm.id, "help-probe");
    assert!(text.contains("## Як перевірити результат"), "{text}");

    // The help of the API reads the same page, and its search finds it.
    let page = server::help::library::page("help-probe").expect("the page in the catalogue");
    assert!(
        page.markdown()
            .unwrap()
            .starts_with("## Призначення\n\nПлан витрат")
    );
    let found = server::help::search::search("план витрат об'єктами", None, 10)
        .unwrap_or_else(|_| panic!("the search answers"));
    let ids: Vec<&str> = found.hits.iter().map(|h| h.page.id.as_str()).collect();
    assert!(ids.contains(&"help-probe"), "{ids:?}");
}

/// No page the API returns names a GitHub repository (its owner and name), in a ticket address
/// or any other; neither does the raw help served by `GET /help/<id>.md`.
#[test]
fn no_embedded_page_names_a_repository() {
    app();
    let repo = Regex::new(r"(?:^|[^\w.])github\.com/[\w.-]+/[\w.-]+").unwrap();
    let ticket = Regex::new(r"github\.com/[\w.-]+/[\w.-]+/issues/\d+").unwrap();
    // A ticket mention, also one renamed to a question number.
    let mention = Regex::new(&format!(r"{} #\d|питання №\s?\d", "issue")).unwrap();
    let mut pages_read = 0;
    for p in pages(None) {
        let Some(text) = p.markdown() else { continue };
        pages_read += 1;
        assert!(!repo.is_match(&text), "{}: {:?}", p.id, repo.find(&text));
        assert!(
            !mention.is_match(&text),
            "{}: {:?}",
            p.id,
            mention.find(&text)
        );
        if p.part == Part::Features {
            let raw = server::help::page(&p.id).unwrap();
            assert!(!ticket.is_match(&raw), "GET /help/{}.md", p.id);
        }
    }
    assert!(pages_read > 30, "{pages_read}");
}

/// The help of the open build says nothing about what only the Enterprise module of
/// explanations provides (the explanation card, opened by the «?» mark or Shift+F1 on a number,
/// the calculation rules of the API, the book of accounting rules): no page, no section, no
/// link. The page of that Enterprise module, `explanations`, describes them. The trace stays:
/// the column «Розрахунок» and the printed calculations are in every build.
#[test]
fn the_open_help_tells_no_explanation_nor_book() {
    const WORDS: &[&str] = &[
        "Пояснення розрахунк",
        "пояснення розрахунк",
        "картка пояснення",
        "картку пояснення",
        "картці пояснення",
        "Shift+F1 на числі",
        "Shift+F1 на полі",
        "Shift+F1 на клітинці",
        "Облікові правила",
        "книга облікових правил",
        "Книга облікових правил",
        "книги облікових правил",
        "книзі правил",
        "Копіювати правило",
        "calcRule",
        "Правило розрахунку",
        "правила розрахунку",
        "explain_amount",
        "#explain",
        "book/",
    ];
    app();
    let mut found = Vec::new();
    for p in pages(Some(Part::Features)) {
        let Some(text) = p.markdown() else { continue };
        for (n, line) in text.lines().enumerate() {
            for w in WORDS.iter().filter(|w| line.contains(**w)) {
                found.push(format!("{}:{}: «{w}»", p.id, n + 1));
            }
        }
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// The program's edition of a «Можливості програми» page keeps the anchors of its file (the
/// limitations summary adds a heading for every page whose section «Обмеження» it includes).
#[test]
fn the_anchors_of_the_features_are_those_of_the_files() {
    app();
    for p in pages(Some(Part::Features)) {
        let Some(raw) = p.text() else { continue };
        let edition = p.markdown_once().unwrap();
        let before: Vec<String> = outline(&raw)
            .into_iter()
            .map(|o| o.heading.anchor)
            .collect();
        let after: Vec<String> = outline(&edition)
            .into_iter()
            .map(|o| o.heading.anchor)
            .collect();
        if p.id == server::help::limits::SUMMARY_PAGE {
            let groups: Vec<String> = server::help::limitation_sources()
                .into_iter()
                .filter(|(_, _, _, s)| !s.items.is_empty())
                .map(|(id, ..)| id)
                .collect();
            let own: Vec<String> = after
                .iter()
                .filter(|a| !groups.contains(a))
                .cloned()
                .collect();
            assert_eq!(before, own, "{}", p.id);
            assert_eq!(after.len(), before.len() + groups.len(), "{}", p.id);
            continue;
        }
        assert_eq!(before, after, "{}", p.id);
    }
}
