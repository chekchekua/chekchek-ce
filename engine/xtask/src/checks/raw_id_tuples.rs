//! `raw-id-tuples`: two raw identifiers (`Id`, `&Id`, `Option<Id>`, `Option<&Id>`) in one pair of
//! parentheses of `engine` or `mod-*`: a parameter `(Id, Id)`, a key of a map, a returned pair, a
//! tuple struct `struct Key(Id, Id)`, a variant of an enum, a closure `Fn(&Id, &Id)`.
//!
//! The rule `raw-id-params` refuses such a pair in the parameters of a function, because the
//! contract and the document swapped still compile. In a tuple they swap as easily, and nothing even
//! names the halves. Each is a `Ref<T>` of its kind, or a field of a struct that names it.

use crate::lexer::{Tok, Token};
use crate::ratchet::{Findings, count};
use crate::rules::{close_of, is_engine_or_module, split_commas, type_is, units};
use crate::workspace::Input;

pub fn run(input: &Input) -> Result<Findings, String> {
    let mut found = Findings::new();
    for (_, unit) in units(input, is_engine_or_module) {
        for (line, tuple) in raw_tuples(&unit.code) {
            count(
                &mut found,
                &unit.path,
                format!("{}:{line} {tuple}", unit.path),
            );
        }
    }
    Ok(found)
}

/// The types in parentheses with two or more raw identifiers: the line and the text of each, with
/// the word before it (`Key(Id, Id)`).
fn raw_tuples(toks: &[Token]) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    for (open, t) in toks.iter().enumerate() {
        if !t.is_punct('(') {
            continue;
        }
        let parts = split_commas(toks, open + 1, close_of(toks, open));
        let raw = parts
            .iter()
            .filter(|part| is_raw_id(toks, after_visibility(toks, (*part).clone())))
            .count();
        if raw < 2 {
            continue;
        }

        let named = open.checked_sub(1).and_then(|i| toks[i].ident());
        let shown: Vec<String> = parts
            .into_iter()
            .map(|part| text_of(&toks[after_visibility(toks, part)]))
            .collect();
        out.push((
            t.line,
            format!("{}({})", named.unwrap_or(""), shown.join(", ")),
        ));
    }
    out
}

/// A raw identifier as a type alone; `name: Id` is a parameter, which the rule `raw-id-params` reads.
fn is_raw_id(toks: &[Token], part: std::ops::Range<usize>) -> bool {
    let part_toks = &toks[part.clone()];
    let named = part_toks.iter().enumerate().any(|(i, t)| {
        let beside = |j: usize| part_toks.get(j).is_some_and(|t| t.is_punct(':'));
        t.is_punct(':') && !beside(i + 1) && !(i > 0 && beside(i - 1))
    });
    !named && type_is(toks, part, &["Id"])
}

/// A field of a tuple struct without its `pub`.
fn after_visibility(toks: &[Token], part: std::ops::Range<usize>) -> std::ops::Range<usize> {
    if !toks.get(part.start).is_some_and(|t| t.is_ident("pub")) {
        return part;
    }
    let restricted = toks.get(part.start + 1).is_some_and(|t| t.is_punct('('));
    let start = if restricted {
        close_of(toks, part.start + 1) + 1
    } else {
        part.start + 1
    };
    start.min(part.end)..part.end
}

fn text_of(toks: &[Token]) -> String {
    toks.iter()
        .map(|t| match &t.tok {
            Tok::Ident(word) => word.clone(),
            Tok::Punct(c) => c.to_string(),
            Tok::Num(n) => n.clone(),
            Tok::Str(_) | Tok::Other => String::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::tokenize;

    #[test]
    fn two_raw_ids_in_a_tuple() {
        let src = "
            fn names(keys: &[(Id, Option<Id>)]) -> Vec<(Id, String, kernel::Id)> { vec![] }
            pub struct Key(pub Id, pub(crate) Id);
            struct Named { by: BTreeMap<(Id, Date, Id), Amount>, own: Id }
            fn f(key: impl Fn(&Id, &Id) -> bool, one: (Id, u8), typed: (Ref<A>, Id)) {}
            fn g(a: Id) { let b = (Id::new(), Id::new()); call(id, other); }
        ";
        assert_eq!(
            raw_tuples(&tokenize(src))
                .into_iter()
                .map(|(line, tuple)| format!("{line} {tuple}"))
                .collect::<Vec<_>>(),
            vec![
                "2 (Id, Option<Id>)",
                "2 (Id, String, kernel::Id)",
                "3 Key(Id, Id)",
                "4 (Id, Date, Id)",
                "5 Fn(&Id, &Id)",
            ]
        );
    }
}
