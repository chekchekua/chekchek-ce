//! `saturate-marks`, `saturate-repeats`: the explanations `// saturate: <why>` of the silent
//! fallbacks ([`super::silent_fallbacks`]). Each marks a place where an absent value quietly becomes
//! a zero or a blank, so each is a place where an error could hide.
//!
//! - `saturate-marks` counts them by file. The number only falls: new code returns an error or
//!   keeps the `Option`.
//! - `saturate-repeats` finds one text over [`REPEATS`] times in a zone ([`crate::zones`]). A reason
//!   copied everywhere explains no place. Either the reason is one, and then one named helper reads
//!   the value, or the reasons differ and each place says its own.
//!
//! The repeats are counted within a zone and not over the tree. Otherwise a text taken out of one
//! module would change the lists of all the others. Copies in several zones are held by the first
//! check: a mark cannot be added anywhere.

use std::collections::BTreeMap;

use super::silent_fallbacks::{self, SATURATE, SATURATE_READER};
use crate::lexer::Token;
use crate::ratchet::{Findings, count};
use crate::workspace::{Input, Unit};
use crate::zones;

/// How often one text may stand in a zone.
pub const REPEATS: usize = 5;

/// An explanation: its line and its text over all its comment lines.
#[derive(Debug, PartialEq, Eq)]
struct Mark {
    line: u32,
    why: String,
}

pub fn marks(input: &Input) -> Result<Findings, String> {
    let mut found = Findings::new();
    for unit in units(input) {
        for mark in marks_of(unit) {
            let place = format!("{}:{} {}", unit.path, mark.line, mark.why);
            count(&mut found, &unit.path, place);
        }
    }
    Ok(found)
}

pub fn repeats(input: &Input) -> Result<Findings, String> {
    let mut by_text: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for unit in units(input) {
        let zone = zones::of_path(&unit.path);
        for mark in marks_of(unit) {
            by_text
                .entry(format!("{zone}: {}", as_key(&mark.why)))
                .or_default()
                .push(format!("{}:{}", unit.path, mark.line));
        }
    }

    let mut found = Findings::new();
    for (key, places) in by_text {
        if places.len() > REPEATS {
            for place in places {
                count(&mut found, &key, place);
            }
        }
    }
    Ok(found)
}

fn units(input: &Input) -> impl Iterator<Item = &Unit> {
    input
        .sources
        .iter()
        .filter(|(krate, _)| silent_fallbacks::is_counted(krate))
        .flat_map(|(_, units)| units)
}

/// The marks of the production code of a file.
fn marks_of(unit: &Unit) -> Vec<Mark> {
    let lines: Vec<&str> = unit.text.lines().collect();
    let mut out = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        let Some(first) = why_of(line) else { continue };
        let mut why = first.to_string();
        let mut last = at;
        if comment_of(line).is_some() {
            while let Some(next) = lines.get(last + 1).copied().and_then(comment_of)
                && why_of(lines[last + 1]).is_none()
            {
                why.push(' ');
                why.push_str(next);
                last += 1;
            }
        }

        // The mark explains the code on its line or the first code under it. That line has no token
        // of the production code when the place is in a test.
        let explained = match comment_of(line) {
            None => at,
            Some(_) => last + 1,
        };
        let line = at as u32 + 1;
        if has_code(&unit.code, explained as u32 + 1) {
            out.push(Mark { line, why });
        }
    }
    out
}

/// The text after `// saturate:` or `// saturate(<reason>):`.
fn why_of(line: &str) -> Option<&str> {
    if let Some((_, why)) = line.split_once(SATURATE) {
        return Some(why.trim());
    }
    let (_, rest) = line.split_once(SATURATE_READER)?;
    let (_, why) = rest.split_once("):")?;
    Some(why.trim())
}

/// The text of a line that is only a comment (`//`, not a doc comment).
fn comment_of(line: &str) -> Option<&str> {
    let text = line.trim_start().strip_prefix("//")?;
    (!text.starts_with('/') && !text.starts_with('!')).then(|| text.trim())
}

fn has_code(code: &[Token], line: u32) -> bool {
    code.binary_search_by_key(&line, |t| t.line).is_ok()
}

/// A text as a key of a list: one spelling for the copies that differ in case, spaces or the final
/// full stop, without the `#` that starts a reason there.
fn as_key(why: &str) -> String {
    let words: Vec<&str> = why.split_whitespace().collect();
    words
        .join(" ")
        .to_lowercase()
        .replace('#', "№")
        .trim_end_matches(['.', ' '])
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::fake;

    const PATH: &str = "modules/x/backend/src/a.rs";

    fn input(src: &str) -> Input {
        fake::input(&[("mod-x", PATH, src)])
    }

    #[test]
    fn a_mark_is_its_whole_comment_in_production_code() {
        let src = "\
fn f() {
    // The rate is optional.
    // saturate: no rate means
    // no recalculation
    let a = x.unwrap_or(0);
    let b = y.unwrap_or(0); // saturate(input): the form being typed
    // an ordinary comment
    let c = 1;
}
#[cfg(test)]
mod tests {
    fn t() {
        // saturate: a test
        let a = x.unwrap_or(0);
    }
}
";
        let found = marks(&input(src)).unwrap();
        assert_eq!(
            found[PATH].at,
            [
                format!("{PATH}:3 no rate means no recalculation"),
                format!("{PATH}:6 the form being typed"),
            ]
        );
    }

    #[test]
    fn a_text_repeated_over_the_limit_is_found() {
        let places = |n: usize, why: &str| {
            format!("    let a = x.unwrap_or(0); // saturate: {why}\n").repeat(n)
        };
        let src = format!(
            "fn f() {{\n{}{}{}}}\n",
            places(5, "Blank is none."),
            places(1, "blank  is none"),
            places(5, "another reason")
        );
        let found = repeats(&input(&src)).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found["mod-x: blank is none"].count, Some(6));
    }
}
