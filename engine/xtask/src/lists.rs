//! The files that hold the accepted places of a check ([`crate::ratchet`] compares them with the
//! tree): `allow/<check>.txt`, or `allow/<check>/<zone>.txt` for a check whose list is cut by zone
//! ([`Check::zoned`]). The keys of the private workspace beside `ce/` lie in a second folder of the
//! same form, which a clone of the public repository does not have.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::checks::Check;
use crate::ratchet::{self, Allowlist, Findings};
use crate::workspace::Input;
use crate::zones;

const PUBLIC: &str = "engine/xtask/allow";

/// The private lists, relative to the root of the public tree. They hold the keys of the private
/// workspace (a path out of the tree, its crates), which the checks see when the repository has it.
const PRIVATE: &str = "../qa/crates/xtask-private/allow";

/// The lists of one check.
pub struct Lists<'a> {
    root: &'a Path,
    check: &'a Check,
    input: &'a Input,
    pub allow: Allowlist,
    /// The files that exist, relative to the root.
    files: Vec<String>,
}

impl<'a> Lists<'a> {
    pub fn read(root: &'a Path, check: &'a Check, input: &'a Input) -> Result<Self, String> {
        let mut lists = Lists {
            root,
            check,
            input,
            allow: Allowlist::new(),
            files: existing(root, check)?,
        };
        for file in &lists.files {
            let text = std::fs::read_to_string(root.join(file))
                .map_err(|e| format!("{}: {e}", shown(file)))?;
            let entries = ratchet::parse(&text).map_err(|e| format!("{}: {e}", shown(file)))?;
            if let Some(key) = entries.keys().find(|key| lists.file_of(key) != *file) {
                return Err(format!(
                    "{}: the entry `{key}` belongs to {}",
                    shown(file),
                    shown(&lists.file_of(key))
                ));
            }
            lists.allow.extend(entries);
        }
        Ok(lists)
    }

    /// Whether the check has no list yet: the first one is written as the tree is.
    pub fn is_new(&self) -> bool {
        self.files.is_empty()
    }

    /// The file of a key, as it is shown to a person.
    pub fn shown_file_of(&self, key: &str) -> String {
        shown(&self.file_of(key))
    }

    fn file_of(&self, key: &str) -> String {
        let folder = if is_private(key, self.input) {
            PRIVATE
        } else {
            PUBLIC
        };
        let name = self.check.name;
        if self.check.zoned() {
            format!("{folder}/{name}/{}.txt", zones::of_key(key))
        } else {
            format!("{folder}/{name}.txt")
        }
    }

    /// Writes the findings to their files, with the reasons of `old`. A file left without entries
    /// stays with its header: two branches that empty and change it still merge.
    pub fn write(&self, findings: Findings, old: &Allowlist) -> Result<(), String> {
        let mut by_file: BTreeMap<String, Findings> = self
            .files
            .iter()
            .map(|file| (file.clone(), Findings::new()))
            .collect();
        if !self.check.zoned() {
            by_file
                .entry(format!("{PUBLIC}/{}.txt", self.check.name))
                .or_default();
        }
        for (key, finding) in findings {
            by_file
                .entry(self.file_of(&key))
                .or_default()
                .insert(key, finding);
        }

        for (file, findings) in by_file {
            let path = self.root.join(&file);
            let folder = path.parent().unwrap_or(self.root);
            std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", shown(&file)))?;
            let text = ratchet::render(&header_of(self.check, &file), &findings, old);
            std::fs::write(&path, text).map_err(|e| format!("{}: {e}", shown(&file)))?;
        }
        Ok(())
    }
}

/// The files of the lists of a check, relative to the root.
fn existing(root: &Path, check: &Check) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for folder in [PUBLIC, PRIVATE] {
        if !check.zoned() {
            let file = format!("{folder}/{}.txt", check.name);
            if root.join(&file).is_file() {
                out.push(file);
            }
            continue;
        }
        let zones = root.join(folder).join(check.name);
        if !zones.is_dir() {
            continue;
        }
        let entries = std::fs::read_dir(&zones).map_err(|e| format!("{}: {e}", zones.display()))?;
        for entry in entries {
            let path: PathBuf = entry
                .map_err(|e| format!("{}: {e}", zones.display()))?
                .path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name.ends_with(".txt") {
                out.push(format!("{folder}/{}/{name}", check.name));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// A file relative to the root as a path of the repository.
fn shown(file: &str) -> String {
    match file.strip_prefix("../") {
        Some(rest) => rest.to_string(),
        None => format!("ce/{file}"),
    }
}

/// Whether a key names the private workspace: a path out of the public tree
/// (`../<folder>/crates/<crate>/src/x.rs`) or a crate whose folder is there.
fn is_private(key: &str, input: &Input) -> bool {
    let names_private_crate = |word: &str| {
        input
            .crates
            .iter()
            .any(|c| c.name == word && c.dir.starts_with("../"))
    };
    key.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|word| !word.is_empty() && *word != "->")
        .any(|word| {
            word.starts_with("../")
                || names_private_crate(word)
                || word.strip_suffix(':').is_some_and(names_private_crate)
        })
}

/// The header of a list, which says what its entries are and how to rewrite it.
fn header_of(check: &Check, file: &str) -> String {
    if check.zoned() {
        return zoned_header(check, file);
    }

    let header = format!(
        "Allowlist of `cargo xtask check-deps`, check `{}` (engine/xtask/README.md).\n{}\n\n\
         Ratchet: the accepted violations of today. Entries may only be removed or their counts\n\
         lowered: a violation that is not listed fails, and so does an entry that no longer\n\
         occurs or whose count changed. Rewrite from the tree (keeps the reasons):\n\
         cargo xtask check-deps --write-allowlists\n\
         Line: <key> [count]  [# reason]",
        check.name,
        wrap(check.about, 96)
    );
    if file.starts_with(PUBLIC) {
        return header;
    }
    format!(
        "{header}\n\nThe keys of the private workspace beside ce/ (its crates and paths): the allowlist\n\
         of the public tree holds only its own (ce/engine/xtask/src/lists.rs, PRIVATE)."
    )
}

fn zoned_header(check: &Check, file: &str) -> String {
    let zone = Path::new(file)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    format!(
        "The zone `{zone}` of the check `{0}` (engine/xtask/README.md, «Переліки за ділянками»).\n\
         The list only shrinks. The places: cargo xtask places {0} <path>\n\
         Rewrite after a fix: cargo xtask check-deps --write-allowlists {0}",
        check.name
    )
}

pub fn wrap(text: &str, width: usize) -> String {
    let mut out = String::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.len() + 1 + word.len() > width {
            out.push_str(&line);
            out.push('\n');
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    out.push_str(&line);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checks::CHECKS;

    /// Every committed list starts with the header that `--write-allowlists` writes. Otherwise each
    /// rewrite changes the file although no entry changed, and the diff of a shrinking list carries
    /// an unrelated header change.
    #[test]
    fn every_list_starts_with_the_header_its_check_writes() {
        let root = crate::workspace::backend_root();
        let mut stale = Vec::new();
        for check in CHECKS {
            let files = existing(&root, check).unwrap();
            assert!(!files.is_empty(), "the check {} has no list", check.name);
            for file in files {
                let text = std::fs::read_to_string(root.join(&file)).unwrap();
                let written = ratchet::render(
                    &header_of(check, &file),
                    &Findings::new(),
                    &Allowlist::new(),
                );
                let committed: String = text
                    .lines()
                    .take_while(|l| l.starts_with('#'))
                    .map(|l| format!("{l}\n"))
                    .collect();
                if committed != written {
                    stale.push(format!(
                        "  {}: cargo xtask check-deps --write-allowlists {}",
                        shown(&file),
                        check.name
                    ));
                }
            }
        }
        assert!(
            stale.is_empty(),
            "the header of an allowlist differs from the one its check writes (the `about` of \
             the check changed without a rewrite of the list):\n{}",
            stale.join("\n")
        );
    }
}
