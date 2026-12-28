//! `orphan-tests`: a file with tests that no module takes in. The compiler never sees such a file,
//! so its tests do not run and nothing says so: a `mod` line lost in a merge, or a file added
//! without one.
//!
//! A test file is every `.rs` under `tests/` of a crate, and a file under `src/` with a `#[test]` or
//! a `#[tokio::test]`. It is taken in when it is a target of `cargo metadata`, or when a file that is
//! taken in names it:
//! `mod name;` (also inside `mod outer { … }` and with `#[path]`), `include!("…")`, or a folder of
//! cases that do not compile, `compile_fail("tests/ui/*.rs")` of `trybuild`.

use std::collections::{BTreeMap, BTreeSet};

use super::{Gate, Rule, Violation, attrs_before, before_visibility, close_of, str_lit};
use crate::lexer::{self, Token};
use crate::workspace::{Crate, Input};

pub const RULE: Rule = Rule {
    name: "orphan-tests",
    guarantee: "a test that is written runs",
    about: "A Rust file with tests (under tests/, or with a #[test] under src/) that no module \
            takes in: add its `mod` line or remove the file. The folders of cases that \
            compile_fail(\"…/*.rs\") reads are taken in.",
    run,
    gate: Gate::Everywhere,
};

pub fn run(input: &Input) -> Vec<Violation> {
    input
        .crates
        .iter()
        .flat_map(|krate| orphans(krate, input))
        .collect()
}

fn orphans(krate: &Crate, input: &Input) -> Vec<Violation> {
    let Some(targets) = input.targets.get(&krate.name) else {
        return Vec::new();
    };
    let files = files_of(krate, input);
    let taken = taken_in(krate, targets, &files);

    files
        .iter()
        .filter(|(path, text)| !taken.contains(**path) && is_test_file(krate, path, text))
        .map(|(path, _)| Violation::new(path, 1, "no module takes in this file with tests"))
        .collect()
}

/// The sources and the tests of a crate, by path.
fn files_of<'a>(krate: &Crate, input: &'a Input) -> BTreeMap<&'a str, &'a str> {
    let sources = input
        .sources
        .get(&krate.name)
        .or_else(|| input.extra_sources.get(&krate.name));
    let tests = input.tests.get(&krate.name);

    let sources = sources.into_iter().flatten();
    let tests = tests.into_iter().flatten();
    sources
        .map(|unit| (unit.path.as_str(), unit.text.as_str()))
        .chain(tests.map(|(path, text)| (path.as_str(), text.as_str())))
        .collect()
}

/// `#[test]`, `#[tokio::test]`, `#[tokio::test(…)]`.
const TEST_ATTRIBUTES: &[&str] = &["#[test]", "::test]", "::test("];

fn is_test_file(krate: &Crate, path: &str, text: &str) -> bool {
    let has_a_test = || TEST_ATTRIBUTES.iter().any(|mark| text.contains(mark));

    path.starts_with(&format!("{}/tests/", krate.dir)) || has_a_test()
}

/// The files that the compiler reads for the targets, and the cases that `trybuild` compiles.
fn taken_in(krate: &Crate, targets: &[String], files: &BTreeMap<&str, &str>) -> BTreeSet<String> {
    let mut taken = BTreeSet::new();
    let mut queue = targets.to_vec();

    while let Some(path) = queue.pop() {
        let Some(text) = files.get(path.as_str()) else {
            continue;
        };
        if !taken.insert(path.clone()) || !may_name_files(text) {
            continue;
        }

        let toks = lexer::tokenize(text);
        let is_root = targets.contains(&path);
        queue.extend(named_files(&toks, &Place::of_file(&path, is_root)));

        let cases = cases_of(&toks, &krate.dir);
        let found = files
            .keys()
            .filter(|file| cases.iter().any(|c| c.has(file)));
        taken.extend(found.map(|file| (*file).to_string()));
    }

    taken
}

/// Whether the text can name another file; most files do not, and they are not split into tokens.
fn may_name_files(text: &str) -> bool {
    let declares_a_module = |rest: &str| {
        let name = rest.trim_start();
        let end = name.find(|c: char| !c.is_alphanumeric() && c != '_' && c != '#');
        end.is_some_and(|end| name[end..].trim_start().starts_with(';'))
    };

    text.contains("include!")
        || text.contains("compile_fail(")
        || text.split("mod ").skip(1).any(declares_a_module)
}

/// Where the files named at some point of a source lie.
struct Place {
    /// The folder of `mod name;`.
    modules: String,
    /// The folder of `#[path = "…"]`.
    paths: String,
    /// The folder of `include!("…")`: that of the file itself.
    file: String,
}

impl Place {
    fn of_file(path: &str, is_root: bool) -> Place {
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        let modules = if is_root || name == "mod.rs" {
            dir.to_string()
        } else {
            format!("{dir}/{}", name.trim_end_matches(".rs"))
        };

        Place {
            modules,
            paths: dir.to_string(),
            file: dir.to_string(),
        }
    }

    /// Inside `mod name { … }`.
    fn inside(&self, name: &str) -> Place {
        let modules = format!("{}/{name}", self.modules);
        Place {
            paths: modules.clone(),
            modules,
            file: self.file.clone(),
        }
    }
}

/// The files that the tokens name; of the two places of a module both are given.
fn named_files(toks: &[Token], place: &Place) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;

    while i < toks.len() {
        if let Some(name) = module_name(toks, i) {
            let after = toks.get(i + 2);
            if after.is_some_and(|t| t.is_punct(';')) {
                out.extend(module_files(toks, i, name, place));
            } else if after.is_some_and(|t| t.is_punct('{')) {
                let close = close_of(toks, i + 2);
                out.extend(named_files(&toks[i + 3..close], &place.inside(name)));
                i = close;
            }
        }
        if let Some(file) = argument(toks, i, "include") {
            out.push(join(&place.file, file));
        }
        i += 1;
    }

    out
}

fn module_name(toks: &[Token], i: usize) -> Option<&str> {
    toks[i].is_ident("mod").then(|| toks.get(i + 1)?.ident())?
}

fn module_files(toks: &[Token], i: usize, name: &str, place: &Place) -> Vec<String> {
    let attributes = attrs_before(toks, before_visibility(toks, i));
    let path = attributes.into_iter().find_map(|range| {
        let at = range.clone().find(|&k| toks[k].is_ident("path"))?;
        str_lit(toks.get(at + 2))
    });

    match path {
        Some(path) => vec![join(&place.paths, path)],
        None => vec![
            format!("{}/{name}.rs", place.modules),
            format!("{}/{name}/mod.rs", place.modules),
        ],
    }
}

/// The literal of `name("…")` or `name!("…")` at `i`.
fn argument<'a>(toks: &'a [Token], i: usize, name: &str) -> Option<&'a str> {
    if !toks[i].is_ident(name) {
        return None;
    }

    let bang = usize::from(toks.get(i + 1)?.is_punct('!'));
    let open = i + 1 + bang;
    toks.get(open)?
        .is_punct('(')
        .then(|| str_lit(toks.get(open + 1)))?
}

/// The files of one `compile_fail("…")`: one path, or `<folder>/*.rs`.
struct Cases {
    path: String,
}

impl Cases {
    fn has(&self, file: &str) -> bool {
        match self.path.strip_suffix("/*.rs") {
            Some(folder) => file.rsplit_once('/').is_some_and(|(dir, _)| dir == folder),
            None => self.path == file,
        }
    }
}

fn cases_of(toks: &[Token], crate_dir: &str) -> Vec<Cases> {
    (0..toks.len())
        .filter_map(|i| argument(toks, i, "compile_fail"))
        .map(|path| Cases {
            path: join(crate_dir, path),
        })
        .collect()
}

/// `path` from the folder `dir`, without `.` and with each `..` resolved where it can be.
fn join(dir: &str, path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();

    for part in dir.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|last| *last != "..") => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }

    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{Tier, Unit};

    /// The orphans of a crate `modules/x/backend` with the targets `src/lib.rs` and `tests/it/main.rs`.
    fn orphans_among(files: &[(&str, &str)]) -> Vec<String> {
        let path = |name: &str| format!("modules/x/backend/{name}");
        let (tests, sources): (Vec<_>, Vec<_>) = files
            .iter()
            .partition(|(name, _)| name.starts_with("tests/"));
        let units = sources
            .iter()
            .map(|(name, text)| Unit::new(&path(name), text));
        let tests = tests
            .iter()
            .map(|(name, text)| (path(name), text.to_string()));

        let mut input = Input {
            crates: vec![Crate {
                name: "mod-x".into(),
                dir: "modules/x/backend".into(),
                deps: vec![],
                external: vec![],
                tier: Tier::ByName,
            }],
            ..Input::default()
        };
        input.sources.insert("mod-x".into(), units.collect());
        input.tests.insert("mod-x".into(), tests.collect());
        input.targets.insert(
            "mod-x".into(),
            vec![path("src/lib.rs"), path("tests/it/main.rs")],
        );

        run(&input)
            .into_iter()
            .map(|v| v.path.replace("modules/x/backend/", ""))
            .collect()
    }

    const TEST: &str = "#[test]\nfn works() {}\n";

    #[test]
    fn a_test_file_without_a_module_is_found() {
        let found = orphans_among(&[
            ("src/lib.rs", "pub mod calc;\n// mod lost;\n"),
            ("src/calc.rs", "#[cfg(test)]\nmod tests;\n"),
            ("src/calc/tests.rs", TEST),
            ("src/calc/lost.rs", "#[tokio::test]\nasync fn works() {}\n"),
            // no tests in it: the file is dead code, but not this rule's
            ("src/calc/dead.rs", "fn f() {}\n"),
            ("tests/it/main.rs", "mod posting;\n"),
            ("tests/it/posting/mod.rs", "mod vat;\n"),
            ("tests/it/posting/vat.rs", TEST),
            ("tests/it/forgotten.rs", TEST),
            // a helper of the tests nobody uses
            ("tests/common/mod.rs", "pub fn base() {}\n"),
        ]);

        assert_eq!(
            found,
            [
                "src/calc/lost.rs",
                "tests/common/mod.rs",
                "tests/it/forgotten.rs"
            ]
        );
    }

    #[test]
    fn a_file_is_taken_in_by_path_by_include_and_inside_a_module() {
        let found = orphans_among(&[
            (
                "src/lib.rs",
                "#[cfg(test)]\n#[path = \"checks/a.rs\"]\npub(crate) mod a;\n\
                 mod outer { mod inner; #[path = \"near.rs\"] mod b; }\n",
            ),
            ("src/checks/a.rs", TEST),
            ("src/outer/inner.rs", TEST),
            ("src/outer/near.rs", TEST),
            ("tests/it/main.rs", "include!(\"../shared/cases.rs\");\n"),
            ("tests/shared/cases.rs", TEST),
        ]);

        assert_eq!(found, Vec::<String>::new());
    }

    #[test]
    fn the_cases_of_trybuild_are_taken_in() {
        let ui = "#[test]\nfn ui() { t.compile_fail(\"tests/ui/*.rs\"); }\n";
        let files = [
            ("src/lib.rs", ""),
            ("tests/it/main.rs", ui),
            ("tests/ui/case.rs", "fn main() {}\n"),
            ("tests/ui/deeper/case.rs", "fn main() {}\n"),
        ];

        assert_eq!(orphans_among(&files), ["tests/ui/deeper/case.rs"]);
    }
}
