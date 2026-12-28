//! `contract`: a ledger module reaches the program only through its contract, the crates
//! `module-sdk` and `module-sdk-ledger` ([`crate::contract`]).
//!
//! Three keys are a ratchet, the work left of moving the modules to the contract:
//!
//! * `dep <crate> <dependency>`: a ledger module depends on a crate of the platform
//!   ([`PLATFORM`]) in any table of its `Cargo.toml`;
//! * `path <file>`: the paths of those crates in a file of the module, its tests included, and
//!   `__macro` of the contract, which only the derives write;
//! * `face <name>`: a name of `module-sdk-ledger` without `// surface: <why>`, or a whole module
//!   taken by `*`.
//!
//! The list only shrinks and has no way to grow: a module that is not in it (a new one) is written
//! on the contract from its first line. A module without a line in it is moved, and then its
//! `module.toml` names the version (`sdk = "2.x"`).
//!
//! The other keys accept no entry: `version <name>`, the change of the surface that the version,
//! `SURFACE.txt` or the changelog does not follow ([`crate::contract::judge`]), and `sdk <module>`,
//! a manifest whose requirement this version does not meet.

use std::collections::BTreeSet;

use crate::contract::{self, SURFACE_FILE};
use crate::lexer::{self, Tok, Token};
use crate::modules::manifest::Tier;
use crate::ratchet::{Findings, count, flag};
use crate::workspace::{Input, is_module_crate};

/// The name of the check: its list is a ratchet of its own ([`crate::ratchet::zero_zone_of`]).
pub const NAME: &str = "contract";

/// The crates of the platform that a ledger module does not name.
pub const PLATFORM: &[&str] = &["engine", "kernel", "print", "regforms", "rusqlite", "store"];

pub fn run(input: &Input) -> Result<Findings, String> {
    let mut out = Findings::new();
    dependencies(input, &mut out);
    for files in input.module_files.values() {
        for (path, text) in files {
            for line in platform_paths(text) {
                count(&mut out, format!("path {path}"), format!("{path}:{line}"));
            }
        }
    }
    let Some(c) = input.contract.as_ref().map_err(Clone::clone)? else {
        return Ok(out);
    };
    surface(c, &mut out);
    manifests(input, c.code.version, &mut out);
    Ok(out)
}

fn dependencies(input: &Input, out: &mut Findings) {
    for c in input.crates.iter().filter(|c| is_module_crate(&c.name)) {
        let named: BTreeSet<&str> = c
            .deps
            .iter()
            .chain(&c.external)
            .map(|d| d.name.as_str())
            .filter(|n| PLATFORM.contains(n))
            .collect();
        for dep in named {
            flag(
                out,
                format!("dep {} {dep}", c.name),
                format!("{}/Cargo.toml", c.dir),
            );
        }
    }
}

fn surface(c: &contract::Contract, out: &mut Findings) {
    for (name, n) in c.code.names.iter().filter(|(_, n)| !n.declared) {
        flag(out, format!("face {name}"), n.at.clone());
    }
    for (glob, at) in &c.code.globs {
        flag(out, format!("face {glob}"), at.clone());
    }
    let verdict = contract::judge(c);
    for (what, why) in &verdict.problems {
        flag(out, format!("version {what}: {why}"), SURFACE_FILE);
    }
    if verdict.problems.is_empty() && verdict.next != c.surface {
        flag(
            out,
            format!("version {SURFACE_FILE}: stale — cargo xtask contract --write"),
            SURFACE_FILE,
        );
    }
}

/// The version in the manifest: a module that is moved names it, and what it names is met.
fn manifests(input: &Input, version: contract::Version, out: &mut Findings) {
    let left: BTreeSet<&str> = out
        .keys()
        .filter_map(|k| {
            let mut words = k.split_whitespace();
            match (words.next(), words.next()) {
                (Some("dep"), Some(krate)) => krate.strip_prefix("mod-"),
                (Some("path"), Some(path)) => path.strip_prefix("modules/")?.split('/').next(),
                _ => None,
            }
        })
        .collect();
    let moved = |code: &str| !left.contains(code);
    let Ok(tree) = &input.modules else { return };
    let mut findings = Vec::new();
    for m in &tree.modules {
        let Ok(manifest) = &m.manifest else { continue };
        let why = match &manifest.sdk {
            Some(r) if !version.meets(r) => format!("requires {r}, the contract is {version}"),
            None if manifest.tier == Tier::Ledger && moved(&manifest.code) => {
                format!(
                    "written on the contract, name it: sdk = \"{}.x\"",
                    version.major
                )
            }
            _ => continue,
        };
        findings.push((format!("sdk {}: {why}", manifest.code), m.shown.clone()));
    }
    for (key, at) in findings {
        flag(out, key, at);
    }
}

/// The lines of the paths into the crates of the platform, also in the strings of attributes
/// (`#[schemars(with = "Option<engine::…>")]`).
fn platform_paths(text: &str) -> Vec<u32> {
    let toks = lexer::tokenize(text);
    let hidden = shadowed(&toks);
    let sees = |name: &str| PLATFORM.contains(&name) && !hidden.contains(name);
    let mut out = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        match &t.tok {
            // `::print::x` is the crate, whatever modules the file has
            Tok::Ident(name)
                if (sees(name) || (PLATFORM.contains(&name.as_str()) && is_absolute(&toks, i)))
                    && is_path_root(&toks, i) =>
            {
                out.push(t.line);
            }
            Tok::Ident(name) if name == contract::MACRO => out.push(t.line),
            Tok::Str(s) => out.extend(
                paths_in_text(s)
                    .filter(|(n, absolute)| *absolute || sees(n))
                    .map(|_| t.line),
            ),
            _ => {}
        }
    }
    out
}

/// Whether `toks[i]` starts a path `x::…` (also `::x::…`), not a segment inside one. In a `use`
/// tree, a name inside the braces of a longer path (`use a::{x::Y}`) is a segment too.
fn is_path_root(toks: &[Token], i: usize) -> bool {
    colons(toks, i + 1)
        && !in_use_branch(toks, i)
        && (i < 2 || !colons(toks, i - 2) || is_absolute(toks, i))
}

/// Whether `::` stands before `toks[i]` and nothing it could belong to: `::engine::x` starts at
/// the crates; `a::engine::x` and `<T>::engine` do not.
fn is_absolute(toks: &[Token], i: usize) -> bool {
    if i < 2 || !colons(toks, i - 2) {
        return false;
    }
    let arrow = i >= 4
        && toks[i - 3].is_punct('>')
        && (toks[i - 4].is_punct('=') || toks[i - 4].is_punct('-'));
    i == 2
        || arrow
        || match &toks[i - 3].tok {
            Tok::Ident(w) => PATH_FOLLOWS.contains(&w.as_str()),
            Tok::Punct(c) => !matches!(c, '>' | ')' | '}'),
            _ => true,
        }
}

/// Whether `toks[j]` and the next one are `::`.
fn colons(toks: &[Token], j: usize) -> bool {
    toks.get(j).is_some_and(|t| t.is_punct(':')) && toks.get(j + 1).is_some_and(|t| t.is_punct(':'))
}

/// The keywords that a path may stand right after.
const PATH_FOLLOWS: &[&str] = &[
    "as", "dyn", "impl", "in", "return", "mut", "for", "use", "where",
];

/// Whether `toks[i]` stands in the braces of a `use` tree under a path (`use a::{…}`).
fn in_use_branch(toks: &[Token], i: usize) -> bool {
    let mut depth = 0usize;
    for j in (0..i).rev() {
        match &toks[j].tok {
            Tok::Punct('}') => depth += 1,
            Tok::Punct('{') if depth > 0 => depth -= 1,
            Tok::Punct('{') => {
                // the braces around `toks[i]`: of a use tree when a `::` leads to them
                return j >= 2 && toks[j - 1].is_punct(':') && toks[j - 2].is_punct(':');
            }
            Tok::Punct(';') if depth == 0 => return false,
            _ => {}
        }
    }
    false
}

/// The names of [`PLATFORM`] that mean something else in a file: a module it declares
/// (`mod regforms;`) or an import of that name (`use super::print;`).
fn shadowed(toks: &[Token]) -> BTreeSet<&'static str> {
    let mut out = BTreeSet::new();
    let mut in_use = false;
    for (i, t) in toks.iter().enumerate() {
        if t.is_ident("use") {
            in_use = true;
        } else if t.is_punct(';') {
            in_use = false;
        }
        let Some(name) = PLATFORM.iter().find(|n| t.is_ident(n)) else {
            continue;
        };
        let before = |c: char| i > 0 && toks[i - 1].is_punct(c);
        let declared = i > 0 && toks[i - 1].is_ident("mod");
        let renamed = i > 0 && toks[i - 1].is_ident("as");
        let ends = toks
            .get(i + 1)
            .is_some_and(|n| n.is_punct(';') || n.is_punct(',') || n.is_punct('}'));
        let imported = in_use
            && (ends || imports_itself(toks, i))
            && (before(':') || before('{') || before(','))
            && !is_absolute(toks, i);
        if declared || (in_use && renamed) || imported {
            out.insert(*name);
        }
    }
    out
}

/// Whether the branch `toks[i]::{…}` of a `use` tree has `self`, so it binds the name too.
fn imports_itself(toks: &[Token], i: usize) -> bool {
    if !colons(toks, i + 1) || !toks.get(i + 3).is_some_and(|t| t.is_punct('{')) {
        return false;
    }
    let mut depth = 0usize;
    for (j, t) in toks.iter().enumerate().skip(i + 3) {
        match &t.tok {
            Tok::Punct('{') => depth += 1,
            Tok::Punct('}') if depth == 1 => return false,
            Tok::Punct('}') => depth -= 1,
            // `self as x` binds another name
            Tok::Ident(w) if w == "self" && depth == 1 => {
                return !toks.get(j + 1).is_some_and(|t| t.is_ident("as"));
            }
            _ => {}
        }
    }
    false
}

/// The crates that start the paths written in a string, and whether `::` stands before them.
fn paths_in_text(text: &str) -> impl Iterator<Item = (&'static str, bool)> + '_ {
    PLATFORM.iter().copied().flat_map(move |name| {
        text.match_indices(name).filter_map(move |(at, _)| {
            let absolute = text[..at].strip_suffix("::");
            let before = absolute.unwrap_or(&text[..at]).chars().next_back();
            let after = text[at + name.len()..].strip_prefix("::")?.chars().next()?;
            let starts =
                !before.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | ':' | '>'));
            (starts && (after.is_ascii_alphabetic() || after == '_'))
                .then_some((name, absolute.is_some()))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checks::fake;
    use crate::workspace::DepKind;

    const NONE: [u32; 0] = [];

    fn lines(text: &str) -> Vec<u32> {
        platform_paths(text)
    }

    #[test]
    fn a_path_counts_where_it_starts_at_a_crate_of_the_platform() {
        assert_eq!(lines("use engine::vat::{VatRate, on_net};"), [1]);
        assert_eq!(
            lines("fn f(a: ::kernel::Amount) -> <T as engine::X>::Y {}"),
            [1, 1]
        );
        assert_eq!(
            lines("use module_sdk_ledger::kernel::Amount;\nuse crate::print::act;"),
            NONE
        );
        assert_eq!(
            lines("#[cfg(test)]\nmod t {\n    use engine::testing::TestApp;\n}"),
            [3]
        );
        assert_eq!(
            lines("#[schemars(with = \"Option<engine::Id>\")]\nstruct A;"),
            [1]
        );
        assert_eq!(
            lines("use module_sdk_ledger::{kernel::Amount, print::data::{Col, Table}};"),
            NONE
        );
        assert_eq!(lines("use module_sdk_ledger::__macro::typed;"), [1]);
        assert_eq!(
            lines("#[serde(default, with = \"engine::vat::attrs::blank_rate\")]\nx: u8,"),
            [1]
        );
        assert_eq!(
            lines("mod print;\n#[serde(with = \"::print::x\")]\n#[serde(with = \"print::x\")]"),
            [2]
        );
        assert_eq!(lines("// engine::X\nlet s = \"the engine: x\";"), NONE);
    }

    #[test]
    fn a_module_of_the_same_name_is_not_the_crate() {
        assert_eq!(lines("pub mod regforms;\nregforms::register(m);"), NONE);
        assert_eq!(
            lines("use super::{common, print};\nprint::register(m);"),
            NONE
        );
        assert_eq!(
            lines("use module_sdk_ledger::{kernel, vat};\nkernel::date!(2026, 1, 1);"),
            NONE
        );
        assert_eq!(
            lines("use crate::queries::store::{self, Row};\nstore::rows(ctx);"),
            NONE
        );
        assert_eq!(
            lines("use crate::store::{self as rows, Row};\nstore::open();"),
            [2]
        );
        assert_eq!(lines("mod print { }\nengine::x();"), [2]);
        assert_eq!(
            lines(
                "mod print;\nuse ::print::format;\nfn f() -> ::print::data::Doc { print::own() }"
            ),
            [2, 3]
        );
        assert_eq!(
            lines("mod print;\nmatch x { None => ::print::format::amount(1) }"),
            [2]
        );
    }

    /// The keys that accept no entry are not in the list, and nothing is missing its reason.
    #[test]
    fn the_list_holds_only_the_modules_not_moved_yet() {
        let path = crate::workspace::backend_root().join("engine/xtask/allow/contract.txt");
        let text = std::fs::read_to_string(&path).expect("allow/contract.txt");
        for key in crate::ratchet::parse(&text).expect("an allowlist").keys() {
            let schedule = key.starts_with("dep mod-") || key.starts_with("path modules/");
            assert!(
                schedule,
                "`{key}`: fix it, the list is only for the modules not moved yet"
            );
        }
    }

    #[test]
    fn a_dependency_on_the_platform_counts_in_every_table() {
        let mut krate = fake::with_deps(
            "mod-new",
            &[
                ("engine", DepKind::Dev),
                ("module-sdk-ledger", DepKind::Normal),
            ],
        );
        krate.external.push(crate::workspace::Dep {
            name: "rusqlite".to_string(),
            kind: DepKind::Normal,
        });
        let out = run(&fake::input(vec![krate], &[])).unwrap();
        let keys: Vec<&str> = out.keys().map(String::as_str).collect();
        assert_eq!(keys, ["dep mod-new engine", "dep mod-new rusqlite"]);
    }
}
