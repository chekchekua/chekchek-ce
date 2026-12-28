//! The database schema of this edition, checked against the epoch 9 format freeze
//! (`engine/schema/e9.freeze`, `engine::platform::schema`).
//!
//! * A fresh database is the release snapshot plus the migrations after it, and it matches the
//!   declarations («схема = оголошення», `App::declaration_mismatches`). After the freeze the
//!   snapshot no longer follows the declarations, so a declaration changed without its migration
//!   fails here.
//! * This build opens a database of the frozen release (the tables its base migrations made and a
//!   row written by it): the migrations after the freeze are applied, the row is kept and the
//!   schema matches the declarations. Before the freeze there is no migration after it, and the
//!   test takes the path of a fresh database; the upgrade gate checks the same with the previous
//!   release's binary.
//! * Every generated migration has its text: `SCHEMA_UPDATE=1` writes a missing one.
//! * The keys of the stored JSON and the values of its lists (`engine/schema/e9.keys.txt`) follow
//!   the declarations until the freeze. After it, they are **only added to**: a body written by an
//!   earlier release is read by its keys. A key may leave the declarations only by the list
//!   `engine/schema/e9.retired-keys.txt`, which names the seeder that moves what it held.
//!
//! ```text
//! cargo test -p edition-community --test product -- schema::
//! SCHEMA_UPDATE=1 cargo test -p edition-community --test product -- schema::   # write the generated texts
//! ```

use std::collections::BTreeSet;
use std::path::PathBuf;

use engine::meta::FieldMeta;
use store::{Ddl, Migration};

/// `ce/`: the file paths of the generated migrations are relative to it.
fn ce() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn app() -> engine::App {
    crate::build_app(None).expect("the application of the edition")
}

fn assert_declared(app: &engine::App, conn: &rusqlite::Connection, what: &str) {
    let problems = app
        .declaration_mismatches(conn)
        .expect("the schema of the base");
    assert!(
        problems.is_empty(),
        "{what}: схема бази має дорівнювати оголошенням table! (після заморожування зміна таблиці — \
         міграція після базової):\n{}",
        problems.join("\n")
    );
}

#[test]
fn a_fresh_base_is_its_declarations() {
    let app = app();
    let conn = app.open_in_memory().expect("a fresh base");
    assert_declared(&app, &conn, "свіжа база");
}

#[test]
fn a_base_of_the_frozen_release_takes_the_migrations_after_it() {
    let app = app();
    // The release migrations: the base migrations, whose tables are those of the snapshot.
    let release: Vec<Migration> = app
        .migrations()
        .iter()
        .filter(|m| matches!(m.ddl, Ddl::Snapshot { .. }))
        .copied()
        .collect();
    assert!(!release.is_empty());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("release.db");
    {
        let mut conn = store::open(&path).unwrap();
        store::migrate(&mut conn, &release).unwrap();
        conn.execute_batch(
            "INSERT INTO sys_core_ui_prefs(key, value, updated_at) \
             VALUES ('probe.freeze', 'збережено', '2026-12-22T00:00:00Z')",
        )
        .unwrap();
    }
    let conn = app.open(&path).expect("the base of the release opens");
    assert_declared(&app, &conn, "база замороженого релізу");
    let mut applied = store::applied_migrations(&conn).unwrap();
    applied.sort();
    let mut all: Vec<String> = app.migrations().iter().map(|m| m.id.to_string()).collect();
    all.sort();
    assert_eq!(
        applied, all,
        "кожна міграція після заморожування застосована"
    );
    let kept: String = conn
        .query_row(
            "SELECT value FROM sys_core_ui_prefs WHERE key = 'probe.freeze'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(kept, "збережено");
}

/// Every generated migration (of the databases and of the catalog) has its text: with
/// `SCHEMA_UPDATE=1` a missing one is generated from the schema that the earlier migrations build
/// and appended to its file; a difference that is not simple is reported, to be written as a
/// migration by hand.
#[test]
fn every_generated_migration_has_its_text() {
    let app = app();
    let mut missing = store::schema::missing_generated(app.migrations()).unwrap();
    missing.extend(store::schema::missing_generated(server::catalog::schema::MIGRATIONS).unwrap());
    if std::env::var_os("SCHEMA_UPDATE").is_some() {
        for m in &missing {
            let path = ce().join(m.path);
            let mut text = std::fs::read_to_string(&path).unwrap();
            text.push_str(&m.block);
            std::fs::write(&path, text).unwrap();
        }
        return;
    }
    assert!(
        missing.is_empty(),
        "міграції без згенерованого тексту (SCHEMA_UPDATE=1 cargo test -p edition-community --test \
         product -- schema:: допише їх):\n{}",
        missing
            .iter()
            .map(|m| format!("{} → {}\n{}", m.id, m.path, m.block))
            .collect::<String>()
    );
}

/// The keys of the stored JSON (the bodies of documents and catalog items, the records of
/// registers), one line per key (`document cash.bank_debit tables.payments.amount`); each value in
/// a list of values is a line too (`… kind=BANK`).
const KEYS: &str = "engine/crates/engine/schema/e9.keys.txt";

/// The keys taken out of the declarations after the freeze, one line each: the key of [`KEYS`], the
/// seeder that moves what the stored bodies hold under it to a field that stays, and the version
/// that has no such key, separated by tabs.
const RETIRED: &str = "engine/crates/engine/schema/e9.retired-keys.txt";

fn field_lines(out: &mut BTreeSet<String>, place: &str, fields: &[FieldMeta]) {
    for f in fields {
        out.insert(format!("{place}{}", f.name));
        // The values that are codes of objects of the model follow their objects.
        if f.enum_source.is_some() || f.subconto_kinds {
            continue;
        }
        for v in f.enum_values.iter().flatten() {
            out.insert(format!("{place}{}={}", f.name, v.value));
        }
    }
}

fn stored_keys(app: &engine::App) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let blank = engine::document::Document::new(
        "x",
        engine::prelude::Id::new(),
        chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
    );
    let blank = serde_json::to_value(blank).unwrap();
    for key in blank.as_object().unwrap().keys() {
        out.insert(format!("document * {key}"));
    }
    for d in app.document_metas() {
        let place = format!("document {} ", d.code);
        field_lines(&mut out, &format!("{place}header."), &d.fields);
        for t in &d.tables {
            out.insert(format!("{place}tables.{}", t.name));
            field_lines(&mut out, &format!("{place}tables.{}.", t.name), &t.fields);
        }
    }
    for c in app.catalog_metas() {
        let place = format!("catalog {} ", c.code);
        field_lines(&mut out, &format!("{place}data."), &c.fields);
        for t in &c.tables {
            out.insert(format!("{place}data.{}", t.name));
            field_lines(&mut out, &format!("{place}data.{}.", t.name), &t.fields);
        }
    }
    for r in app.register_defs() {
        for d in &r.dims {
            out.insert(format!("register {} {}", r.code, d.name));
            for v in d.values.iter().flatten() {
                out.insert(format!("register {} {}={}", r.code, d.name, v.value));
            }
        }
        for res in &r.resources {
            out.insert(format!("register {} {}", r.code, res.name));
        }
    }
    for r in app.info_register_defs() {
        for d in &r.dims {
            out.insert(format!("infoRegister {} {}", r.code, d.name));
            for v in d.values.iter().flatten() {
                out.insert(format!("infoRegister {} {}={}", r.code, d.name, v.value));
            }
        }
        field_lines(&mut out, &format!("infoRegister {} ", r.code), &r.values);
    }
    out
}

/// The keys the list [`RETIRED`] lets go and what is wrong with it: a key that no release has
/// stored or that is declared, a seeder the build does not have, a version that is not one.
fn retired_keys(
    list: &str,
    held: &BTreeSet<String>,
    now: &BTreeSet<String>,
    seeders: &BTreeSet<String>,
) -> (BTreeSet<String>, Vec<String>) {
    let (mut keys, mut problems) = (BTreeSet::new(), Vec::new());
    for line in list.lines() {
        let [key, seeder, version] = line.split('\t').collect::<Vec<_>>()[..] else {
            problems.push(format!("{line}: очікується ключ, засівальник і версія"));
            continue;
        };
        if !held.contains(key) {
            problems.push(format!("{key}: такого ключа немає в {KEYS}"));
        }
        if now.contains(key) {
            problems.push(format!("{key}: ключ оголошено, його не вилучено"));
        }
        if !seeders.contains(seeder) {
            problems.push(format!("{key}: засівальника «{seeder}» немає"));
        }
        let parts: Vec<&str> = version.split('.').collect();
        if parts.len() != 3 || parts.iter().any(|p| p.parse::<u32>().is_err()) {
            problems.push(format!("{key}: «{version}» — не версія"));
        }
        keys.insert(key.to_string());
    }
    (keys, problems)
}

#[test]
fn only_a_listed_key_with_its_seeder_may_leave() {
    let set = |keys: &[&str]| -> BTreeSet<String> { keys.iter().map(|k| k.to_string()).collect() };
    let (held, now) = (set(&["a", "b", "c"]), set(&["a"]));
    let seeders = set(&["engine.moves_b"]);
    let (keys, problems) = retired_keys("b\tengine.moves_b\t0.25.0\n", &held, &now, &seeders);
    assert_eq!((keys, problems), (set(&["b"]), Vec::new()));
    for wrong in [
        "b\tengine.unknown\t0.25.0",
        "b\tengine.moves_b",
        "b\tengine.moves_b\tsoon",
        "a\tengine.moves_b\t0.25.0",
        "d\tengine.moves_b\t0.25.0",
    ] {
        let (_, problems) = retired_keys(wrong, &held, &now, &seeders);
        assert_eq!(problems.len(), 1, "{wrong}: {problems:#?}");
    }
}

/// A key or a value, once stored, stays within this epoch of the format: after the freeze no line of the list is ever lost, except
/// the keys of the list [`RETIRED`]. A renamed key is a new key (the old one is still read).
/// `SCHEMA_UPDATE=1` writes the list before the freeze and adds the new lines after it.
#[test]
fn the_keys_of_the_stored_json_are_only_added() {
    let app = app();
    let now = stored_keys(&app);
    let file = ce().join(KEYS);
    // saturate: the first run writes the list
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    // `ext` of a body, of a row and of a card is kept for the fields of the external services
    let taken: Vec<&String> = now
        .iter()
        .filter(|l| l.ends_with(".ext") || l.ends_with(" ext"))
        .collect();
    assert!(taken.is_empty(), "ключ `ext` зарезервовано: {taken:?}");
    let held: BTreeSet<String> = text.lines().map(str::to_string).collect();
    let frozen = engine::platform::schema::freeze()
        .expect("e9.freeze")
        .is_some();
    // A database without the table of the seeders: every seeder of the build.
    let blank = rusqlite::Connection::open_in_memory().unwrap();
    let seeders: BTreeSet<String> = app
        .pending_seeders(&blank)
        .unwrap()
        .into_iter()
        .map(str::to_string)
        .collect();
    let list = std::fs::read_to_string(ce().join(RETIRED)).expect(RETIRED);
    let (retired, problems) = retired_keys(&list, &held, &now, &seeders);
    assert!(problems.is_empty(), "{RETIRED}: {problems:#?}");
    let lost: Vec<&String> = held
        .difference(&now)
        .filter(|k| !retired.contains(*k))
        .collect();
    if frozen {
        assert!(
            lost.is_empty(),
            "ключі збереженого JSON після заморожування лише додаються, а цих в оголошеннях уже \
             немає (тіла попередніх релізів їх мають):\n{lost:#?}\nКлюч вилучають лише рядком у \
             {RETIRED} із засівальником, що переносить набране"
        );
    }
    if std::env::var_os("SCHEMA_UPDATE").is_some() {
        let lines: Vec<String> = now
            .into_iter()
            .chain(retired)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|l| l + "\n")
            .collect();
        std::fs::write(&file, lines.concat()).unwrap();
        return;
    }
    let new: Vec<&String> = now.difference(&held).collect();
    assert!(
        lost.is_empty() && new.is_empty(),
        "{KEYS} відстав від оголошень (SCHEMA_UPDATE=1 cargo test -p edition-community --test \
         product -- schema::).\nНемає в оголошеннях: {lost:#?}\nНових: {new:#?}"
    );
}
