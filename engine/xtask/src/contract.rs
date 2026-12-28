//! The contract of the modules as the sources write it: the names of `module-sdk` (the shared part
//! and the rights of an extension) and of `module-sdk-ledger` (the rights of a ledger module), its
//! version `module_sdk::SDK_VERSION`, the list of the names with the version each came in
//! (`module-sdk-ledger/SURFACE.txt`) and the history (`module-sdk/CHANGELOG.md`).
//!
//! The version is not a decision of a person: the difference between the names of the code and
//! those of the last released version says which version the change needs. An added name needs a
//! minor version, a removed one a major version, and a name is removed only after it has stood
//! deprecated for its term ([`Term`]). It is a rule of building this program, not a promise to the
//! authors of modules: the API of the modules is not stable yet (`module_sdk::version`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use crate::checks::module_surface;
use crate::lexer::{self, Tok, Token};
use crate::workspace;

/// The crate of the shared part, with the version.
pub const SDK: &str = "module-sdk";
/// The crate of the ledger modules, with the list of the names.
pub const LEDGER: &str = "module-sdk-ledger";
/// The list of the names, relative to `ce/`.
pub const SURFACE_FILE: &str = "engine/crates/module-sdk-ledger/SURFACE.txt";
/// The history of the contract, relative to `ce/`.
pub const CHANGELOG_FILE: &str = "engine/crates/module-sdk/CHANGELOG.md";

/// The module of the contract that only the derives and macros name.
pub const MACRO: &str = "__macro";

/// A version of the contract, `major.minor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
}

impl Version {
    pub const fn new(major: u32, minor: u32) -> Version {
        Version { major, minor }
    }

    pub fn parse(text: &str) -> Option<Version> {
        let (major, minor) = text.split_once('.')?;
        Some(Version::new(major.parse().ok()?, minor.parse().ok()?))
    }

    /// Whether the requirement of a module (`"2.x"`, `"2.3"`) is met by this version.
    pub fn meets(self, requirement: &str) -> bool {
        let Some((major, minor)) = requirement.split_once('.') else {
            return false;
        };
        major.parse() == Ok(self.major)
            && (minor == "x" || minor.parse::<u32>().is_ok_and(|m| m <= self.minor))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// A name of the contract in the code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    /// `path:line`.
    pub at: String,
    /// It says why it is in the contract (`// surface: <why>`); always true in `module-sdk`, whose
    /// names are its own items with their documentation.
    pub declared: bool,
    /// `#[deprecated(since = "2.1.0", …)]`.
    pub deprecated: Option<Version>,
}

/// The contract in the code.
#[derive(Debug, Clone, Default)]
pub struct Code {
    pub version: Version,
    /// By the full path (`module_sdk_ledger::vat::VatRates`).
    pub names: BTreeMap<String, Name>,
    /// Whole modules taken by `*`, which no list can hold: `(path::*, at)`.
    pub globs: Vec<(String, String)>,
}

/// A line of `SURFACE.txt`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub since: Version,
    pub deprecated: Option<Version>,
}

/// `SURFACE.txt`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Surface {
    pub version: Version,
    /// The last version given to the authors of modules: a name up to it is held by the rule of
    /// [`Term`], after it the names of the version in work come and go.
    pub released: Version,
    pub names: BTreeMap<String, Entry>,
}

/// Everything the check reads.
#[derive(Debug, Clone, Default)]
pub struct Contract {
    pub code: Code,
    pub surface: Surface,
    pub changelog: String,
}

/// Loads the contract of the workspace; `None` in a tree without the crate of the ledger modules.
pub fn load(root: &Path) -> Result<Option<Contract>, String> {
    let dir = |name: &str| format!("engine/crates/{name}");
    if !root.join(dir(LEDGER)).join("src/lib.rs").is_file() {
        return Ok(None);
    }
    let sdk = workspace::read_sources(root, &dir(SDK))?;
    let ledger = workspace::read_sources(root, &dir(LEDGER))?;
    let read = |file: &str| {
        std::fs::read_to_string(root.join(file)).map_err(|e| format!("ce/{file}: {e}"))
    };
    Ok(Some(Contract {
        code: code(&sdk, &ledger)?,
        surface: Surface::parse(&read(SURFACE_FILE)?)
            .map_err(|e| format!("ce/{SURFACE_FILE}: {e}"))?,
        changelog: read(CHANGELOG_FILE)?,
    }))
}

/// The contract that the sources of the two crates write (`(path, text)` of every file).
pub fn code(sdk: &[(String, String)], ledger: &[(String, String)]) -> Result<Code, String> {
    let mut out = Code {
        version: version_of(sdk)?,
        ..Code::default()
    };
    names_of("module_sdk", sdk, &mut out)?;
    names_of("module_sdk_ledger", ledger, &mut out)?;
    Ok(out)
}

/// `SDK_VERSION: SdkVersion = SdkVersion { major: 2, minor: 0 }`.
fn version_of(sdk: &[(String, String)]) -> Result<Version, String> {
    for (_, text) in sdk {
        let toks = lexer::tokenize(text);
        let Some(at) = toks.iter().position(|t| t.is_ident("SDK_VERSION")) else {
            continue;
        };
        let number = |field: &str| {
            let i = (at..toks.len()).find(|&i| toks[i].is_ident(field))?;
            match &toks.get(i + 2)?.tok {
                Tok::Num(n) => n.parse::<u32>().ok(),
                _ => None,
            }
        };
        if toks.get(at + 1).is_some_and(|t| t.is_punct(':'))
            && let (Some(major), Some(minor)) = (number("major"), number("minor"))
        {
            return Ok(Version::new(major, minor));
        }
    }
    Err(format!(
        "{SDK}: no `SDK_VERSION = SdkVersion {{ major, minor }}`"
    ))
}

/// Collects the names of one crate from its root and the modules it declares `pub`.
fn names_of(krate: &str, files: &[(String, String)], out: &mut Code) -> Result<(), String> {
    let root = files
        .iter()
        .find(|(p, _)| p.ends_with("/src/lib.rs"))
        .ok_or_else(|| format!("{krate}: no src/lib.rs"))?;
    let dir = root.0.trim_end_matches("lib.rs").to_string();
    let mut reader = Reader {
        files,
        dir,
        reason: None,
        out,
    };
    reader.file(root, &[krate.to_string()])
}

struct Reader<'a> {
    files: &'a [(String, String)],
    /// `…/src/`.
    dir: String,
    /// The line of the first attribute of the item read now.
    reason: Option<u32>,
    out: &'a mut Code,
}

impl Reader<'_> {
    fn file(&mut self, file: &(String, String), prefix: &[String]) -> Result<(), String> {
        let toks = lexer::strip_cfg_test(lexer::tokenize(&file.1));
        self.items(file, &toks, prefix)
    }

    fn items(
        &mut self,
        file: &(String, String),
        toks: &[Token],
        prefix: &[String],
    ) -> Result<(), String> {
        for item in lexer::items(toks) {
            let start = lexer::after_attrs(toks, item.start);
            let attrs = &toks[item.start..start];
            // `__macro`: what the derives write; no name of the contract (checks/contract.rs refuses
            // a path to it in a module)
            if attrs.iter().any(|t| t.is_ident("hidden"))
                && toks[start..item.end].iter().any(|t| t.is_ident(MACRO))
            {
                continue;
            }
            let deprecated = deprecated(attrs);
            // the reason may stand above the attributes of the item
            self.reason = attrs.first().map(|t| t.line);
            let body = &toks[start..item.end];
            if body.first().is_some_and(|t| t.is_ident("macro_rules")) {
                let exported = toks[item.start..start]
                    .iter()
                    .any(|t| t.is_ident("macro_export"));
                if let (true, Some(name)) = (exported, body.get(2).and_then(Token::ident)) {
                    // an exported macro stands at the root of its crate
                    self.name(file, &prefix[..1], name, body[0].line, deprecated);
                }
                continue;
            }
            // the types that the macro of `module-sdk/src/code.rs` makes
            if body.first().is_some_and(|t| t.is_ident("code_type")) {
                if let Some(t) = body.get(3)
                    && let Some(name) = t.ident()
                {
                    self.name(file, prefix, name, t.line, deprecated);
                }
                continue;
            }
            let public = body.first().is_some_and(|t| t.is_ident("pub"))
                && !body.get(1).is_some_and(|t| t.is_punct('('));
            if public {
                self.public(file, &body[1..], prefix, deprecated)?;
            }
        }
        Ok(())
    }

    /// One `pub` item, its tokens after `pub`.
    fn public(
        &mut self,
        file: &(String, String),
        body: &[Token],
        prefix: &[String],
        deprecated: Option<Version>,
    ) -> Result<(), String> {
        let Some(word) = body.first().and_then(Token::ident) else {
            return Ok(());
        };
        if word == "use" {
            for (path, line) in use_leaves(&body[1..]) {
                let Some(name) = path.last() else { continue };
                if name == "*" {
                    let at = format!("{}:{line}", file.0);
                    let glob = format!("{}::{}", prefix.join("::"), path.join("::"));
                    self.out.globs.push((glob, at));
                } else {
                    self.name(file, prefix, name, line, deprecated);
                }
            }
            return Ok(());
        }
        if word == "mod" {
            let Some(name) = body.get(1).and_then(Token::ident) else {
                return Ok(());
            };
            let inner: Vec<String> = prefix.iter().cloned().chain([name.to_string()]).collect();
            if body.get(2).is_some_and(|t| t.is_punct('{')) {
                let end = lexer::skip_group(body, 2);
                return self.items(file, &body[3..end.saturating_sub(1)], &inner);
            }
            let path = format!("{}{}", self.dir, inner[1..].join("/"));
            let next = self
                .files
                .iter()
                .find(|(p, _)| *p == format!("{path}.rs") || *p == format!("{path}/mod.rs"))
                .ok_or_else(|| format!("{}: no file of `pub mod {name}`", file.0))?;
            return self.file(next, &inner);
        }
        // `const fn f`, `unsafe trait T`: the name follows the last keyword
        let keywords = [
            "const", "fn", "struct", "enum", "trait", "type", "static", "unsafe", "async",
        ];
        let named = body
            .iter()
            .find(|t| t.ident().is_some_and(|w| !keywords.contains(&w)));
        if let Some(t) = named
            && let Some(name) = t.ident()
        {
            self.name(file, prefix, name, t.line, deprecated);
        }
        Ok(())
    }

    fn name(
        &mut self,
        file: &(String, String),
        prefix: &[String],
        name: &str,
        line: u32,
        deprecated: Option<Version>,
    ) {
        let full = format!("{}::{name}", prefix.join("::"));
        let declared = prefix[0] == "module_sdk"
            || module_surface::declared(&file.1, line)
            || self
                .reason
                .is_some_and(|l| module_surface::declared(&file.1, l));
        self.out.names.insert(
            full,
            Name {
                at: format!("{}:{line}", file.0),
                declared,
                deprecated,
            },
        );
    }
}

/// The `since` of `#[deprecated(since = "2.1.0", …)]` among the attributes of an item: a semver
/// version (clippy refuses another form), whose patch is always 0 — the contract has none.
fn deprecated(attrs: &[Token]) -> Option<Version> {
    let at = attrs.iter().position(|t| t.is_ident("deprecated"))?;
    let since = (at..attrs.len()).find(|&i| attrs[i].is_ident("since"))?;
    match &attrs.get(since + 2)?.tok {
        Tok::Str(v) => Version::parse(v.strip_suffix(".0").filter(|v| v.contains('.'))?),
        _ => None,
    }
}

/// The leaves of a use tree: the path (its last segment the name it binds, or `*`) and its line.
fn use_leaves(toks: &[Token]) -> Vec<(Vec<String>, u32)> {
    fn tree(
        toks: &[Token],
        mut i: usize,
        path: &[String],
        out: &mut Vec<(Vec<String>, u32)>,
    ) -> usize {
        let mut path = path.to_vec();
        loop {
            let Some(t) = toks.get(i) else { return i };
            if t.is_punct('{') {
                i += 1;
                while toks.get(i).is_some_and(|t| !t.is_punct('}')) {
                    i = tree(toks, i, &path, out);
                    if toks.get(i).is_some_and(|t| t.is_punct(',')) {
                        i += 1;
                    }
                }
                return i + 1;
            }
            if t.is_punct('*') {
                path.push("*".to_string());
                out.push((path, t.line));
                return i + 1;
            }
            if t.is_punct(':') {
                i += 1;
                continue;
            }
            let Some(name) = t.ident() else { return i + 1 };
            if name != "self" {
                path.push(name.to_string());
            }
            i += 1;
            if toks.get(i).is_some_and(|t| t.is_punct(':')) {
                continue;
            }
            if toks.get(i).is_some_and(|t| t.is_ident("as")) {
                if let Some(alias) = toks.get(i + 1).and_then(Token::ident) {
                    path.pop();
                    path.push(alias.to_string());
                }
                i += 2;
            }
            out.push((path, t.line));
            return i;
        }
    }
    let mut out = Vec::new();
    tree(toks, 0, &[], &mut out);
    out
}

impl Surface {
    pub fn parse(text: &str) -> Result<Surface, String> {
        let mut out = Surface::default();
        let version = |n: usize, word: Option<&str>| {
            word.and_then(Version::parse)
                .ok_or_else(|| format!("line {}: a version is <major>.<minor>", n + 1))
        };
        for (n, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or_default();
            let mut words = line.split_whitespace();
            let Some(first) = words.next() else { continue };
            match first {
                "version" => out.version = version(n, words.next())?,
                "released" => out.released = version(n, words.next())?,
                name => {
                    let since = version(n, words.next())?;
                    let deprecated = match words.next() {
                        None => None,
                        Some("deprecated") => Some(version(n, words.next())?),
                        Some(other) => {
                            return Err(format!("line {}: unknown word `{other}`", n + 1));
                        }
                    };
                    if out
                        .names
                        .insert(name.to_string(), Entry { since, deprecated })
                        .is_some()
                    {
                        return Err(format!("line {}: `{name}` is listed twice", n + 1));
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn render(&self) -> String {
        let mut out = String::from(
            "# The contract of the modules: every name of `module-sdk` and `module-sdk-ledger` with the\n\
             # version it came in. Written by `cargo xtask contract --write` from the sources; checked by\n\
             # `cargo xtask check-deps contract`. `released` is the last version given to the authors: a\n\
             # name up to it is a promise, a release raises it to `version`.\n\n",
        );
        let _ = writeln!(
            out,
            "version {}\nreleased {}\n",
            self.version, self.released
        );
        for (name, e) in &self.names {
            let _ = write!(out, "{name} {}", e.since);
            if let Some(v) = e.deprecated {
                let _ = write!(out, " deprecated {v}");
            }
            out.push('\n');
        }
        out
    }
}

/// How long this check keeps a deprecated name at least (a rule of the build, not a period of
/// compatibility promised to the authors of modules).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Term {
    /// The released minor versions that carry it deprecated.
    pub minors: u32,
    pub months: u32,
}

impl Term {
    /// The term of a name: for the wide part of the ledger modules below 3.0 one minor version is
    /// enough.
    pub fn of(name: &str, released: Version) -> Term {
        if name.starts_with("module_sdk_ledger::") && released.major < 3 {
            Term {
                minors: 1,
                months: 0,
            }
        } else {
            Term {
                minors: 2,
                months: 6,
            }
        }
    }
}

/// What the code needs of the list and of the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    /// The list as the code asks for it.
    pub next: Surface,
    /// Why the change is not allowed as it stands: `(name or file, what to do)`.
    pub problems: Vec<(String, String)>,
}

/// Compares the code with the list of the last run.
pub fn judge(c: &Contract) -> Verdict {
    let (code, old) = (&c.code, &c.surface);
    let mut problems = Vec::new();
    let mut problem = |what: &str, why: String| problems.push((what.to_string(), why));

    let v = code.version;
    let r = old.released;
    if !(v == r || v == Version::new(r.major, r.minor + 1) || v == Version::new(r.major + 1, 0)) {
        problem(
            "SDK_VERSION",
            format!(
                "{v} does not follow the released {r}: the next version is {} or {}",
                Version::new(r.major, r.minor + 1),
                Version::new(r.major + 1, 0)
            ),
        );
    }

    let history = History::parse(&c.changelog);
    let section = history.of(v);
    if section.is_none() {
        problem(CHANGELOG_FILE, format!("no section `## {v} — <date>`"));
    }
    let covered = |name: &str| section.is_none_or(|s| s.names(name));

    let mut next = Surface {
        version: v,
        released: r,
        names: BTreeMap::new(),
    };
    for (name, n) in &code.names {
        let was = old.names.get(name);
        let since = was.map_or(v, |e| e.since);
        if v == r && (was.is_none() || since > r) {
            problem(
                name,
                format!("added after the released {r}: raise the minor version"),
            );
        }
        if since == v && v > r && !covered(name) {
            problem(
                name,
                format!("added in {v} without a line in {CHANGELOG_FILE}"),
            );
        }
        if let Some(d) = n.deprecated {
            if d > v {
                problem(
                    name,
                    format!("deprecated since {d}, but the contract is {v}"),
                );
            } else if d == v && !covered(name) {
                problem(
                    name,
                    format!("deprecated in {v} without a line in {CHANGELOG_FILE}"),
                );
            }
        }
        next.names.insert(
            name.clone(),
            Entry {
                since,
                deprecated: n.deprecated,
            },
        );
    }
    for (name, e) in &old.names {
        // a name of the version in work was promised to nobody
        if code.names.contains_key(name) || e.since > r {
            continue;
        }
        if v.major == r.major {
            problem(
                name,
                format!(
                    "removed: a name of the released {r} goes only with {}",
                    Version::new(r.major + 1, 0)
                ),
            );
            continue;
        }
        if let Err(why) = served(name, *e, r, v, &history) {
            problem(name, why);
        } else if !covered(name) {
            problem(
                name,
                format!("removed in {v} without a line in {CHANGELOG_FILE}"),
            );
        }
    }
    Verdict { next, problems }
}

/// Whether a removed name stood deprecated for its [`Term`].
fn served(name: &str, e: Entry, r: Version, v: Version, history: &History) -> Result<(), String> {
    let Some(d) = e.deprecated else {
        return Err("removed without having been deprecated".to_string());
    };
    let term = Term::of(name, r);
    let minors = if d.major == r.major {
        (r.minor + 1).saturating_sub(d.minor)
    } else {
        u32::MAX
    };
    if minors < term.minors {
        return Err(format!(
            "deprecated since {d}, removed after {minors} minor version(s): it lives at least {}",
            term.minors
        ));
    }
    if term.months == 0 {
        return Ok(());
    }
    match (
        history.of(d).and_then(|s| s.month),
        history.of(v).and_then(|s| s.month),
    ) {
        (Some(from), Some(to)) if to.saturating_sub(from) >= term.months => Ok(()),
        (Some(_), Some(_)) => Err(format!(
            "deprecated since {d}: it lives at least {} months",
            term.months
        )),
        _ => Err(format!("{CHANGELOG_FILE} has no date of {d} or {v}")),
    }
}

/// The sections of the changelog.
struct History<'a> {
    sections: Vec<(Version, Section<'a>)>,
}

struct Section<'a> {
    /// Months since year 0 of the date in its heading.
    month: Option<u32>,
    /// The names in backticks: whole, or `prefix::*`.
    quoted: BTreeSet<&'a str>,
}

impl<'a> History<'a> {
    fn parse(text: &'a str) -> History<'a> {
        let mut sections: Vec<(Version, Section)> = Vec::new();
        for line in text.lines() {
            if let Some(head) = line.strip_prefix("## ") {
                let mut words = head.split_whitespace();
                if let Some(v) = words.next().and_then(Version::parse) {
                    let month = words.find_map(month);
                    let quoted = BTreeSet::new();
                    sections.push((v, Section { month, quoted }));
                }
            } else if let Some((_, s)) = sections.last_mut() {
                s.quoted.extend(line.split('`').skip(1).step_by(2));
            }
        }
        History { sections }
    }

    fn of(&self, v: Version) -> Option<&Section<'a>> {
        self.sections.iter().find(|(w, _)| *w == v).map(|(_, s)| s)
    }
}

impl Section<'_> {
    fn names(&self, name: &str) -> bool {
        self.quoted.iter().any(|q| match q.strip_suffix('*') {
            Some(prefix) => prefix.ends_with("::") && name.starts_with(prefix),
            None => *q == name,
        })
    }
}

/// The month of a date `YYYY-MM-DD`.
fn month(word: &str) -> Option<u32> {
    let mut parts = word.split('-').map(str::parse::<u32>);
    match (parts.next(), parts.next(), parts.next()) {
        (Some(Ok(y)), Some(Ok(m)), Some(Ok(_))) => Some(y * 12 + m),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
