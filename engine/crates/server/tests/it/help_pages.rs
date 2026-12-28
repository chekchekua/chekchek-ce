//! Lints the «Можливості програми» help pages: those of the engine (`engine/docs/help/`, listed in
//! `index.yaml` with the `id` and the `order` of their front matter) and those the modules register
//! from their folders (`ModuleBuilder::help_page`). Every page has a valid front matter and the
//! mandatory sections «Як перевірити результат» and «Обмеження…». The case runner checks a page's `clients:` against the private
//! client requirements.

use std::path::PathBuf;

use engine::platform::help_pages::HelpPage;
use serde_json::Value;

fn features_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/help")
}

fn index() -> Vec<serde_yaml::Value> {
    let text = std::fs::read_to_string(features_dir().join("index.yaml")).expect("index.yaml");
    let v: serde_yaml::Value = serde_yaml::from_str(&text).expect("index.yaml is YAML");
    v["pages"].as_sequence().expect("pages").clone()
}

/// The pages the modules of the edition register.
fn module_pages() -> Vec<HelpPage> {
    let app = crate::app_builder().build().expect("app builds");
    app.module_help_pages().to_vec()
}

/// The status and the mandatory sections of a page.
fn check_page(name: &str, text: &str) -> server::help::FrontMatter {
    let (fm, body) =
        server::help::parse_page(text).unwrap_or_else(|e| panic!("{name}: front matter: {e}"));
    assert!(
        ["ready", "partial", "planned"].contains(&fm.status.as_str()),
        "{name}: status {}",
        fm.status
    );
    let headings: Vec<String> = server::help::headings(body)
        .into_iter()
        .filter(|h| h.level == 2)
        .map(|h| h.text)
        .collect();
    assert!(
        headings.iter().any(|h| h == "Як перевірити результат"),
        "{name}: «## Як перевірити результат» is mandatory"
    );
    assert!(
        headings.iter().any(|h| h.starts_with("Обмеження")),
        "{name}: «## Обмеження і спрощення» is mandatory"
    );
    assert!(
        !text.contains("/home/") || text.contains("/home/alice"),
        "{name}: home path"
    );
    fm
}

#[test]
fn index_lists_unique_ids_and_files() {
    let pages = index();
    let mut ids: Vec<&str> = pages.iter().map(|p| p["id"].as_str().unwrap()).collect();
    let mut files: Vec<&str> = pages.iter().map(|p| p["file"].as_str().unwrap()).collect();
    for (p, f) in pages.iter().zip(&files) {
        let id = p["id"].as_str().unwrap();
        assert!(f.ends_with(&format!("-{id}.md")), "{f} must be NN-{id}.md");
        assert!(p["order"].as_i64().is_some(), "{id}: order");
    }
    let n = ids.len();
    ids.sort();
    ids.dedup();
    files.sort();
    files.dedup();
    assert_eq!(ids.len(), n, "ids are unique");
    assert_eq!(files.len(), n, "files are unique");
}

#[test]
fn every_page_has_front_matter_and_the_mandatory_sections() {
    let pages = index();
    let mut checked = 0;
    for entry in std::fs::read_dir(features_dir())
        .unwrap()
        .filter_map(|e| e.ok())
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".md") || name.starts_with('_') {
            continue;
        }
        let text = std::fs::read_to_string(entry.path()).unwrap();
        let fm = check_page(&name, &text);
        let listed = pages
            .iter()
            .find(|p| p["file"].as_str() == Some(name.as_str()))
            .unwrap_or_else(|| panic!("{name} is not in index.yaml"));
        assert_eq!(listed["id"].as_str(), Some(fm.id.as_str()), "{name}: id");
        assert_eq!(listed["order"].as_i64(), Some(fm.order), "{name}: order");
        checked += 1;
    }
    assert!(checked >= 1, "at least 19-admin.md");
    // The front matter of a page of a module says what its registration says and an order of its
    // own: without one the page would stand after the pages of the program.
    let modules = module_pages();
    for page in &modules {
        let name = format!("{} ({})", page.slug, page.module);
        let fm = check_page(&name, &page.markdown);
        assert_eq!(fm.id, page.slug, "{name}: id");
        assert_eq!(fm.title, page.title, "{name}: title");
        assert!(fm.order > 0, "{name}: order");
        assert!(
            pages.iter().all(|p| p["id"].as_str() != Some(&page.slug)),
            "{name}: index.yaml has a page with this address"
        );
    }
    assert!(!modules.is_empty(), "the modules register their pages");
}

#[test]
fn the_index_json_has_every_listed_page() {
    let json: Value = serde_json::to_value(server::help::index_of(&module_pages())).unwrap();
    let ids: Vec<&str> = json
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    for p in index() {
        assert!(ids.contains(&p["id"].as_str().unwrap()));
    }
    let orders: Vec<i64> = json
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["order"].as_i64().unwrap())
        .collect();
    assert!(orders.windows(2).all(|w| w[0] <= w[1]), "sorted by order");
}

/// `SectionMeta.help` is the `id` of a page of the help (the client opens `/help/<help>`), not a
/// file name.
#[test]
fn every_section_links_to_a_page_of_the_index() {
    let app = crate::app_builder().build().expect("app builds");
    let ids: Vec<String> = server::help::index_of(app.module_help_pages())
        .into_iter()
        .map(|p| p.id)
        .collect();
    for s in app.sections() {
        assert!(
            ids.contains(&s.help),
            "section «{}»: help «{}» is no address of the help",
            s.code,
            s.help
        );
    }
}

/// The contents of the «Можливості програми» help as the server serves them
/// (`GET /help/index.json`: every page's id and title, in order) are pinned in
/// `tests/data/help-contents.txt`, so no page about a module the program lacks appears unnoticed
/// («Без сервісу нічого не видно»). For a deliberate change, run
/// `HELP_CONTENTS_UPDATE=1 cargo test -p server --test it -- help_pages::`; the file's diff shows
/// it. The rule book (`help.book.*`) has its own tests.
#[test]
fn the_contents_of_the_help_match_their_pin() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/help-contents.txt");
    let mut text = String::from(
        "# The contents of the help «Можливості програми» as ledgerd serves them (GET /help/index.json):\n\
         # id<TAB>title, in their order. Written by\n\
         # HELP_CONTENTS_UPDATE=1 cargo test -p server --test it -- help_pages::\n",
    );
    for p in server::help::index_of(&module_pages()) {
        text.push_str(&format!("{}\t{}\n", p.id, p.title));
    }
    if std::env::var_os("HELP_CONTENTS_UPDATE").is_some() {
        std::fs::write(&path, &text).expect("write tests/data/help-contents.txt");
        return;
    }
    let pinned = std::fs::read_to_string(&path).unwrap_or_default();
    if pinned != text {
        let old: Vec<&str> = pinned.lines().filter(|l| !l.starts_with('#')).collect();
        let new: Vec<&str> = text.lines().filter(|l| !l.starts_with('#')).collect();
        let gone: Vec<&&str> = old.iter().filter(|l| !new.contains(l)).collect();
        let came: Vec<&&str> = new.iter().filter(|l| !old.contains(l)).collect();
        panic!(
            "the contents of the help changed (tests/data/help-contents.txt): a deliberate change — \
             HELP_CONTENTS_UPDATE=1 cargo test -p server --test it -- help_pages::\n\
             gone: {gone:?}\nnew: {came:?}{}",
            if gone.is_empty() && came.is_empty() {
                "\n(the same pages in another order or with another header)"
            } else {
                ""
            }
        );
    }
}

/// `GET /help/synonyms.yaml` serves the search synonyms of the help when the file exists; the
/// content is the file itself.
#[test]
fn synonyms_are_served_as_the_file() {
    let file = std::fs::read_to_string(features_dir().join("synonyms.yaml")).ok();
    assert_eq!(server::help::synonyms(), file);
}

/// The headings by the old rule of `/help/index.json`, which did not number repeated anchors:
/// the oracle of [`the_anchors_of_the_pages_did_not_change`].
fn legacy_headings(body: &str) -> Vec<server::help::Heading> {
    let mut out = Vec::new();
    let mut fenced = false;
    for line in body.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let after = trimmed.trim_start_matches('#');
        let Ok(level) = u8::try_from(trimmed.len() - after.len()) else {
            continue;
        };
        if level == 0 || level > 6 || !after.starts_with(' ') {
            continue;
        }
        let raw = after.trim().trim_end_matches('#').trim();
        let (text, anchor) = match raw.rsplit_once("{#") {
            Some((t, a)) if a.ends_with('}') => {
                (t.trim().to_string(), a.trim_end_matches('}').to_string())
            }
            _ => (raw.to_string(), server::help::anchor_of(raw)),
        };
        out.push(server::help::Heading {
            level,
            text,
            anchor,
        });
    }
    out
}

/// Every «Можливості програми» page gets the same anchors from the old rule and the current one: a
/// repeated heading has its explicit `{#…-2}`, so no two headings of a page share an anchor, and
/// the old rule (no numbering of repeats) gives the same anchors as the current one.
#[test]
fn the_anchors_of_the_pages_did_not_change() {
    let mut texts: Vec<(String, String)> = index()
        .iter()
        .filter_map(|p| {
            let file = p["file"].as_str()?;
            let text = std::fs::read_to_string(features_dir().join(file)).ok()?;
            Some((file.to_string(), text))
        })
        .collect();
    texts.extend(module_pages().into_iter().map(|p| (p.slug, p.markdown)));
    assert!(texts.len() > 20, "{}", texts.len());
    for (name, text) in &texts {
        let body = server::help::parse_page(text).map_or(text.as_str(), |(_, b)| b);
        let legacy = legacy_headings(body);
        let mut anchors: Vec<&str> = legacy.iter().map(|h| h.anchor.as_str()).collect();
        anchors.sort_unstable();
        let count = anchors.len();
        anchors.dedup();
        assert_eq!(
            anchors.len(),
            count,
            "{name}: a repeated heading without its {{#…-2}}"
        );
        assert_eq!(server::help::headings(body), legacy, "{name}");
    }
}
