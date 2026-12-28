//! The version rule and the lexer of the surface on small crates.

use super::*;

fn file(krate: &str, name: &str, text: &str) -> (String, String) {
    (
        format!("engine/crates/{krate}/src/{name}"),
        text.to_string(),
    )
}

fn sdk(major: u32, minor: u32, rest: &str) -> Vec<(String, String)> {
    vec![file(
        SDK,
        "lib.rs",
        &format!(
            "pub const SDK_VERSION: SdkVersion = SdkVersion {{ major: {major}, minor: {minor} }};\n{rest}"
        ),
    )]
}

fn ledger(text: &str) -> Vec<(String, String)> {
    vec![file(LEDGER, "lib.rs", text)]
}

/// A contract whose list is of the released `released` and holds `listed`.
fn contract(
    (major, minor): (u32, u32),
    names: &str,
    released: Version,
    listed: &str,
    changelog: &str,
) -> Contract {
    let mut code = code(&sdk(major, minor, ""), &ledger(names)).unwrap();
    code.names.remove("module_sdk::SDK_VERSION");
    let text = format!("version {released}\nreleased {released}\n{listed}");
    Contract {
        code,
        surface: Surface::parse(&text).unwrap(),
        changelog: changelog.to_string(),
    }
}

fn problems(c: &Contract) -> Vec<String> {
    judge(c)
        .problems
        .into_iter()
        .map(|(what, why)| format!("{what}: {why}"))
        .collect()
}

const A: &str = "// surface: a\npub use engine::A;\n";
const B: &str = "// surface: b\npub use engine::B;\n";

#[test]
fn the_names_come_from_uses_items_inline_modules_and_files() {
    let files = vec![
        file(
            LEDGER,
            "lib.rs",
            "pub mod vat;\nmod inner { pub struct Hidden; }\n\
             // surface: what for\npub use engine::{A, b::C as D};\npub(crate) use engine::E;\n",
        ),
        file(
            LEDGER,
            "vat.rs",
            "// surface: rates\npub use engine::vat::VatRates;\n\
             pub mod liability {\n    pub use engine::vat::liability::direct;\n}\n\
             // surface: a verb\npub const fn verb(x: u32) -> u32 { x }\n",
        ),
    ];
    let code = code(
        &sdk(2, 0, "#[macro_export]\nmacro_rules! req { () => {} }"),
        &files,
    )
    .unwrap();
    let names: Vec<(&str, bool)> = code
        .names
        .iter()
        .map(|(n, x)| (n.as_str(), x.declared))
        .collect();
    assert_eq!(
        names,
        [
            ("module_sdk::SDK_VERSION", true),
            ("module_sdk::req", true),
            ("module_sdk_ledger::A", true),
            ("module_sdk_ledger::D", true),
            ("module_sdk_ledger::vat::VatRates", true),
            ("module_sdk_ledger::vat::liability::direct", false),
            ("module_sdk_ledger::vat::verb", true),
        ]
    );
    assert_eq!(code.version, Version::new(2, 0));
}

#[test]
fn a_whole_module_is_no_name() {
    let code = code(
        &sdk(2, 0, ""),
        &ledger("// surface: all\npub use engine::vat::*;"),
    )
    .unwrap();
    assert_eq!(code.globs.len(), 1);
}

#[test]
fn the_list_reads_back_from_its_text() {
    let c = contract(
        (2, 0),
        A,
        Version::new(1, 0),
        "",
        "## 2.0 — 2026-12-24\n`module_sdk_ledger::*`",
    );
    let next = judge(&c).next;
    assert_eq!(Surface::parse(&next.render()).unwrap(), next);
}

#[test]
fn an_added_name_needs_a_minor_version_and_a_line_of_the_history() {
    let r = Version::new(2, 0);
    let both = format!("{A}{B}");
    let listed = "module_sdk_ledger::A 2.0";
    let same = contract((2, 0), &both, r, listed, "## 2.0 — 2026-12-24\n");
    assert_eq!(
        problems(&same),
        ["module_sdk_ledger::B: added after the released 2.0: raise the minor version"]
    );
    let silent = contract((2, 1), &both, r, listed, "## 2.1 — 2027-02-01\n");
    assert_eq!(problems(&silent).len(), 1, "{:?}", problems(&silent));
    let told = contract(
        (2, 1),
        &both,
        r,
        listed,
        "## 2.1 — 2027-02-01\n- `module_sdk_ledger::B`\n",
    );
    assert_eq!(problems(&told), Vec::<String>::new());
    let since = judge(&told).next.names["module_sdk_ledger::B"].since;
    assert_eq!(since, Version::new(2, 1));
}

#[test]
fn a_name_of_the_version_in_work_comes_and_goes() {
    let c = contract(
        (2, 1),
        A,
        Version::new(2, 0),
        "module_sdk_ledger::A 2.0\nmodule_sdk_ledger::B 2.1",
        "## 2.1 — 2027-02-01\n",
    );
    assert_eq!(problems(&c), Vec::<String>::new());
}

#[test]
fn a_released_name_goes_only_with_a_major_version_after_its_term() {
    let r = Version::new(2, 1);
    let log = "## 3.0 — 2027-09-01\n- `module_sdk_ledger::B`, `module_sdk::B`\n## 2.1 — 2027-02-01\n## 2.0 — 2026-12-24\n";
    let gone = |v, listed: &str| {
        problems(&contract(
            v,
            A,
            r,
            &format!("module_sdk_ledger::A 2.0\n{listed}"),
            log,
        ))
    };
    let minor = gone((2, 1), "module_sdk_ledger::B 2.0 deprecated 2.1");
    assert_eq!(
        minor,
        ["module_sdk_ledger::B: removed: a name of the released 2.1 goes only with 3.0"]
    );
    let sudden = gone((3, 0), "module_sdk_ledger::B 2.0");
    assert_eq!(
        sudden,
        ["module_sdk_ledger::B: removed without having been deprecated"]
    );
    // the part of the ledger modules is provisional in 2.x: one minor version
    assert_eq!(
        gone((3, 0), "module_sdk_ledger::B 2.0 deprecated 2.1"),
        Vec::<String>::new()
    );
    // the part of the extensions: two minor versions and six months
    assert_eq!(gone((3, 0), "module_sdk::B 1.0 deprecated 2.1").len(), 1);
    assert_eq!(
        gone((3, 0), "module_sdk::B 1.0 deprecated 2.0"),
        Vec::<String>::new()
    );
}

#[test]
fn a_deprecation_is_read_from_the_attribute() {
    let text = "// surface: a\n#[deprecated(since = \"2.1.0\", note = \"use B\")]\npub fn a() {}\n";
    let code = code(&sdk(2, 1, ""), &ledger(text)).unwrap();
    let a = &code.names["module_sdk_ledger::a"];
    assert_eq!(a.deprecated, Some(Version::new(2, 1)));
    assert!(a.declared);
}

#[test]
fn a_version_does_not_jump() {
    let c = contract(
        (2, 3),
        A,
        Version::new(2, 0),
        "module_sdk_ledger::A 2.0",
        "## 2.3 — 2027-02-01\n",
    );
    assert_eq!(problems(&c).len(), 1);
}

#[test]
fn a_requirement_is_met_within_its_major_version() {
    let v = Version::new(2, 3);
    assert!(v.meets("2.x") && v.meets("2.3") && v.meets("2.0"));
    assert!(!v.meets("2.4") && !v.meets("1.x") && !v.meets("two"));
}
