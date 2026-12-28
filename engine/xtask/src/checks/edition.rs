//! `edition`: the program stands alone. What it takes from outside its own folder, a clone of the
//! open repository does not have:
//!
//! * `outside-dep`: a path dependency of a workspace member points outside `ce/`
//!   (`cargo metadata`);
//! * `link <file>`: a symbolic link leads out of `ce/`;
//! * `escape <file>`: a path leaves its crate (for the crate of a module, the folder of the module,
//!   `ce/modules/<code>/`) and is not in [`ESCAPES`] (each with its target and reason). The paths
//!   are those of `include!`, `include_str!`, `include_bytes!`, `#[path]`, `#[folder]` (the
//!   embedding of rust-embed) and of a string literal with `..` in a `build.rs`. The literals of
//!   the argument are joined and resolved from the folder of the file, or from the crate for
//!   `CARGO_MANIFEST_DIR` and in a build script.
//!
//! No allowlist accepts a finding: the check fails outright. This file itself, [`SELF`], is not
//! read for escapes, because its tests hold the samples it must refuse.

use std::collections::BTreeSet;

use crate::ratchet::Findings;
use crate::workspace::{Crate, Input};

/// The paths of `ce/` that leave their crate on purpose: `(file, the target relative to the
/// repository, why)`.
pub const ESCAPES: &[(&str, &str, &str)] = &[
    (
        "ce/engine/xtask/src/lib.rs",
        "ce/engine/crates/store/src/table.rs",
        "the rule of the names of the tables: xtask compiles the very file of `store` \
         (`#[path]`), so the checks of the source read the rule the declarations compile against",
    ),
    (
        "ce/engine/crates/server/build.rs",
        "ce",
        "the root of the program and what lies under it: `git describe` of the version (git \
         finds the repository from it), the default web build `engine/app/build/web`, the help \
         `engine/docs/help` the release embeds, the examples of the methods \
         `engine/docs/api/examples` of the OpenRPC document",
    ),
    (
        "ce/engine/crates/server/src/web.rs",
        "ce/engine/docs/help",
        "the help «Можливості програми» embedded into ledgerd",
    ),
    (
        "ce/engine/crates/server/tests/scenarios/contract.rs",
        "ce/modules/cash/backend/tests/fixtures/statement_march_utf8.txt",
        "a test of the contract reads a fixture of the bank statements of mod-cash",
    ),
    (
        "ce/modules/statements/backend/src/regforms/import.rs",
        "ce/engine/crates/regforms/xsd",
        "a test of the import of the financial statements reads a sample XML of the tax service",
    ),
    (
        "ce/edition/tests/product/main.rs",
        "ce/engine/crates/server/tests/it/app_client.rs",
        "the tests of the binary `ledgerd` of the Community edition (CE-EDITION: they live with the \
         binary, `CARGO_BIN_EXE_ledgerd`) drive it with the HTTP client of the tests of the server, \
         one copy for both",
    ),
];

/// This file: its tests hold the samples the check must refuse.
const SELF: &str = "ce/engine/xtask/src/checks/edition.rs";

pub fn run(input: &Input) -> Result<Findings, String> {
    let e = &input.edition;

    let mut refused: Vec<String> = e
        .outside_deps
        .iter()
        .map(|d| {
            format!(
                "  outside-dep {d}: a path dependency outside ce/ — the program takes nothing \
                 from there"
            )
        })
        .collect();
    refused.extend(links(&e.links));
    refused.extend(escapes(&e.files, &input.crates));

    if refused.is_empty() {
        return Ok(Findings::new());
    }

    Err(format!(
        "the program takes something from outside its folder ce/, which a clone of the open \
         repository does not have; no allowlist accepts it\n{}",
        refused.join("\n")
    ))
}

/// `path` with `.` and `..` resolved (`/`-separated, relative to the repository); `None` when it
/// climbs above the root.
fn normalize(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(p),
        }
    }
    Some(parts.join("/"))
}

fn links(links: &[(String, String)]) -> Vec<String> {
    links
        .iter()
        .filter_map(|(path, target)| {
            let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
            let resolved = if target.starts_with('/') {
                None
            } else {
                normalize(&format!("{dir}/{target}"))
            };
            let outside = resolved.as_deref().is_none_or(|r| !r.starts_with("ce/"));
            outside.then(|| {
                format!(
                    "  link {path} -> {target}: a symbolic link out of ce/ — the program \
                     reads nothing through it"
                )
            })
        })
        .collect()
}

/// The string literals of `s` (`"…"` with escapes, and raw `r"…"` / `r#"…"#`), in order.
fn literals(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'r' && (b.get(i + 1) == Some(&b'"') || b.get(i + 1) == Some(&b'#')) {
            let hashes = b[i + 1..].iter().take_while(|&&c| c == b'#').count();
            let open = i + 1 + hashes;
            if b.get(open) == Some(&b'"') {
                let close = format!("\"{}", "#".repeat(hashes));
                if let Some(end) = s[open + 1..].find(&close) {
                    out.push(s[open + 1..open + 1 + end].to_string());
                    i = open + 1 + end + close.len();
                    continue;
                }
            }
        }
        if b[i] == b'"' {
            let mut j = i + 1;
            let mut lit = String::new();
            while j < b.len() && b[j] != b'"' {
                if b[j] == b'\\' && j + 1 < b.len() {
                    j += 1;
                    lit.push(char::from(b[j]));
                } else {
                    lit.push(char::from(b[j]));
                }
                j += 1;
            }
            out.push(lit);
            i = j + 1;
            continue;
        }
        i += 1;
    }
    out
}

/// Whether the byte `at` of `line` is inside a string literal (an odd number of unescaped quotes
/// before it).
fn in_string(line: &str, at: usize) -> bool {
    let mut inside = false;
    let mut escaped = false;
    for c in line[..at].chars() {
        match c {
            '\\' if inside && !escaped => escaped = true,
            '"' if !escaped => inside = !inside,
            _ => escaped = false,
        }
        if c != '\\' {
            escaped = false;
        }
    }
    inside
}

/// The argument of the call whose `(` is at `open`: the text up to the matching `)`.
fn argument(s: &str, open: usize) -> &str {
    let mut depth = 0usize;
    for (k, c) in s[open..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return &s[open + 1..open + k];
                }
            }
            _ => {}
        }
    }
    &s[open + 1..]
}

/// The paths a Rust file names for the compiler: `(line, the path relative to the folder of the
/// file, or to the crate when `from_crate`)`.
fn included(text: &str, build_script: bool) -> Vec<(usize, String, bool)> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let code = line.trim_start();
        if code.starts_with("//") {
            continue;
        }
        if build_script {
            for lit in literals(line) {
                if lit.contains("..") {
                    out.push((n + 1, lit, true));
                }
            }
            continue;
        }
        for mac in ["include!(", "include_str!(", "include_bytes!("] {
            for (i, _) in line.match_indices(mac) {
                if i > 0 && line[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                // A call written inside a string (a sample of a test) is no call.
                if in_string(line, i) {
                    continue;
                }
                // The argument may go on over the next lines.
                let at =
                    text.lines().take(n).map(|l| l.len() + 1).sum::<usize>() + i + mac.len() - 1;
                let arg = argument(text, at);
                if arg.contains("OUT_DIR") {
                    continue;
                }
                // `env!("CARGO_MANIFEST_DIR")` stands for the crate, so its literal is not part of
                // the path.
                let joined: String =
                    literals(&arg.replace("env!(\"CARGO_MANIFEST_DIR\")", "")).concat();
                if joined.is_empty() {
                    continue;
                }
                let from_crate = arg.contains("CARGO_MANIFEST_DIR");
                out.push((n + 1, joined, from_crate));
            }
        }
        for attr in ["#[path", "#[folder"] {
            if let Some(i) = code.find(attr)
                && let Some(lit) = literals(&code[i..]).into_iter().next()
                && !lit.starts_with('$')
            {
                out.push((n + 1, lit, attr == "#[folder"));
            }
        }
    }
    out
}

fn escapes(files: &[(String, String)], crates: &[Crate]) -> Vec<String> {
    let mut out = Vec::new();
    let mut used = BTreeSet::new();
    for (path, text) in files
        .iter()
        .filter(|(p, _)| p.ends_with(".rs") && p != SELF)
    {
        // The crate of the file is the longest crate directory that contains it.
        let Some(krate) = crates
            .iter()
            .map(|c| format!("ce/{}", c.dir))
            .filter(|d| path.starts_with(&format!("{d}/")))
            .max_by_key(String::len)
        else {
            continue;
        };
        let build_script = path == &format!("{krate}/build.rs");
        let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
        for (n, lit, from_crate) in included(text, build_script) {
            let base = if from_crate { krate.as_str() } else { dir };
            let target = normalize(&format!("{base}/{}", lit.trim_start_matches('/')));
            // A module is its whole folder: its crate reads its help, its templates, its data.
            let home = krate
                .strip_suffix("/backend")
                .filter(|m| m.starts_with("ce/modules/"))
                .unwrap_or(&krate);
            let inside = target
                .as_deref()
                .is_some_and(|t| t == home || t.starts_with(&format!("{home}/")));
            if inside {
                continue;
            }
            let shown = target
                .clone()
                .unwrap_or_else(|| "<above the repository>".into());
            // An ESCAPES target covers everything under it (a data folder); the repository root
            // covers only itself.
            let allowed = ESCAPES.iter().position(|(f, t, _)| {
                f == path
                    && target.as_deref().is_some_and(|x| {
                        x == *t || (!t.is_empty() && x.starts_with(&format!("{t}/")))
                    })
            });
            if let Some(k) = allowed {
                used.insert(k);
            } else {
                out.push(format!(
                    "  escape {path}:{n}: `{lit}` leads out of its crate to `{shown}` — a path the \
                     compiler or the build script takes from outside; a legitimate one — a row of \
                     ESCAPES in ce/engine/xtask/src/checks/edition.rs with the reason"
                ));
            }
        }
    }
    // A row whose path is gone is stale, unless its file is not in the tree at all (the test
    // samples provide only some files).
    for (k, (f, t, _)) in ESCAPES.iter().enumerate() {
        if !used.contains(&k) && files.iter().any(|(p, _)| p == f) {
            out.push(format!(
                "  escape {f}: its row of ESCAPES (to `{t}`) is no longer used — drop it \
                 (ce/engine/xtask/src/checks/edition.rs)"
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::Edition;

    fn krate(name: &str, dir: &str) -> Crate {
        Crate {
            name: name.into(),
            dir: dir.into(),
            deps: vec![],
            external: vec![],
            tier: crate::workspace::Tier::ByName,
        }
    }

    fn input(edition: Edition) -> Input {
        Input {
            crates: vec![
                krate("xtask", "xtask"),
                krate("server", "engine/crates/server"),
                krate("kernel", "engine/crates/kernel"),
                krate("engine", "engine/crates/engine"),
                krate("regforms", "engine/crates/regforms"),
                krate("mod-vat", "modules/vat/backend"),
            ],
            edition,
            ..Input::default()
        }
    }

    fn file(path: &str, text: &str) -> (String, String) {
        (path.to_string(), text.to_string())
    }

    fn clean() -> Edition {
        Edition {
            files: vec![file(
                "ce/engine/crates/kernel/src/lib.rs",
                "//! the leaf of the program\n",
            )],
            ..Edition::default()
        }
    }

    fn refused(e: Edition) -> String {
        run(&input(e)).expect_err("a finding")
    }

    /// A symbolic link out of ce/.
    #[test]
    fn a_link_out_of_backend_is_refused() {
        for (path, target) in [
            ("ce/engine/crates/kernel/src/x", "/etc/hostname"),
            ("ce/engine/crates/kernel/src/y", "../../../../../docs/x.md"),
        ] {
            let mut e = clean();
            e.links.push((path.into(), target.into()));
            assert!(refused(e).contains(&format!("link {path}")), "{path}");
        }
        let mut e = clean();
        e.links.push((
            "ce/engine/crates/kernel/src/z".into(),
            "../../engine/src/lib.rs".into(),
        ));
        assert_eq!(run(&input(e)), Ok(Findings::new()));
    }

    /// Includes, the attributes of the compiler, a build script and a path dependency.
    #[test]
    fn a_path_out_of_the_crate_is_refused_by_substance() {
        // An include whose literals leave the crate.
        let mut e = clean();
        e.files.push(file(
            "ce/engine/crates/kernel/src/lib.rs",
            "const P: &str = include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../../../../\", \"secret/prices.yaml\"));\n",
        ));
        let err = refused(e);
        assert!(
            err.contains("escape ce/engine/crates/kernel/src/lib.rs:1"),
            "{err}"
        );
        assert!(err.contains("`secret/prices.yaml`"), "{err}");
        // The same holds for a #[path] and a literal in a build script.
        let mut e = clean();
        e.files.push(file(
            "ce/engine/crates/kernel/src/m.rs",
            "#[path = \"../../../../x/y.rs\"]\nmod y;\n",
        ));
        e.files.push(file(
            "ce/engine/crates/kernel/build.rs",
            "let d = root.join(\"../../../other\");\n",
        ));
        let err = refused(e);
        assert!(
            err.contains("escape ce/engine/crates/kernel/src/m.rs:1"),
            "{err}"
        );
        assert!(
            err.contains("escape ce/engine/crates/kernel/build.rs:1"),
            "{err}"
        );
        // Inside the crate: not an escape; the listed ones: allowed.
        let mut e = clean();
        e.files.push(file(
            "ce/engine/crates/kernel/src/a/b.rs",
            "include_str!(\"../../templates/x.typ\");\n",
        ));
        e.files.push(file(
            "ce/engine/crates/server/src/web.rs",
            "#[folder = \"$OBLIK_WEB_DIR\"]\n#[folder = \"../../docs/help/\"]\n",
        ));
        e.files.push(file(
            "ce/engine/crates/regforms/build.rs",
            "let x = manifest.join(\"xsd\");\n",
        ));
        // The crate of a module reads its module folder, not the folder of another module.
        e.files.push(file(
            "ce/modules/vat/backend/src/lib.rs",
            "include_str!(\"../../docs/vat.md\");\n",
        ));
        assert_eq!(run(&input(e)), Ok(Findings::new()));
        let mut e = clean();
        e.files.push(file(
            "ce/modules/vat/backend/src/lib.rs",
            "include_str!(\"../../../trade/docs/trade.md\");\n",
        ));
        assert!(refused(e).contains("escape ce/modules/vat/backend/src/lib.rs:1"));
        // A path dependency out of ce/ (cargo metadata).
        let mut e = clean();
        e.outside_deps
            .push("server -> other-domain (/ws/other/crates/domain)".into());
        assert!(refused(e).contains("outside-dep server -> other-domain"));
    }

    #[test]
    fn literals_and_paths_are_read() {
        assert_eq!(literals(r##"a("x\"y", r#"z"w"#)"##), ["x\"y", "z\"w"]);
        assert_eq!(
            normalize("backend/crates/a/../b/./c").as_deref(),
            Some("backend/crates/b/c")
        );
        assert_eq!(normalize("a/../.."), None);
    }
}
