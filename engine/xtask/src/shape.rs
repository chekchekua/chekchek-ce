//! The shape of a function as a reader sees it: how many lines of code its body has, how many
//! steps it takes and whether a blank line separates them. The checks of [`crate::checks`]
//! `code_shape` measure with it.
//!
//! A line of code is a line with a token on it. Comments and blank lines do not count, so an
//! explanation or a pause never makes a function «longer».

use std::ops::Range;

use crate::lexer::{Tok, Token, skip_group};

/// A function with a body: an item, a method, a default method of a trait or a function inside
/// another one (its lines count for both).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    /// The line of `fn`.
    pub line: u32,
    /// The tokens of the body, with its braces.
    pub body: Range<usize>,
}

/// The functions of a file, in the order of the text.
pub fn functions(toks: &[Token]) -> Vec<Function> {
    let mut out = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        if !t.is_ident("fn") {
            continue;
        }
        let Some(name) = toks.get(i + 1).and_then(Token::ident) else {
            continue;
        };
        if let Some(open) = body_of(toks, i + 2) {
            out.push(Function {
                name: name.to_string(),
                line: t.line,
                body: open..skip_group(toks, open),
            });
        }
    }
    out
}

/// The `{` of the body of a signature that goes on at `toks[from]`; `None` for a declaration
/// without a body.
fn body_of(toks: &[Token], from: usize) -> Option<usize> {
    let mut i = from;
    loop {
        match toks.get(i)?.tok {
            Tok::Punct('{') => return Some(i),
            Tok::Punct(';') => return None,
            Tok::Punct('(' | '[') => i = skip_group(toks, i),
            _ => i += 1,
        }
    }
}

/// The last line of a token: a string literal may go over several.
fn last_line(t: &Token) -> u32 {
    match &t.tok {
        Tok::Str(s) => {
            let breaks = s.bytes().filter(|b| *b == b'\n').count();
            t.line + u32::try_from(breaks).unwrap_or(u32::MAX - t.line)
        }
        _ => t.line,
    }
}

/// The lines of code of `toks`: the lines that hold a token.
pub fn code_lines(toks: &[Token]) -> u32 {
    let mut count = 0;
    let mut counted_to = 0;
    for t in toks {
        let first = t.line.max(counted_to + 1);
        let last = last_line(t);
        if last >= first {
            count += last - first + 1;
            counted_to = last;
        }
    }
    count
}

/// Whether a blank line stands anywhere between the tokens. A blank line inside a string literal is
/// part of the text, not a pause in the code. `lines` are the lines of the whole file.
pub fn has_blank_line(toks: &[Token], lines: &[&str]) -> bool {
    toks.windows(2).any(|pair| {
        (last_line(&pair[0]) + 1..pair[1].line).any(|line| {
            lines
                .get(line as usize - 1)
                .is_some_and(|text| text.trim().is_empty())
        })
    })
}

/// The steps of a body: its statements at the top level, with the value at its end.
pub fn steps(body: &[Token]) -> usize {
    let end = body.len().saturating_sub(1);
    let mut count = 0;
    let mut start = 1;
    let mut i = 1;
    while i < end {
        match body[i].tok {
            Tok::Punct(';') => {
                count += 1;
                i += 1;
                start = i;
            }
            Tok::Punct('{') if is_block_statement(&body[start]) => {
                i = skip_group(body, i);
                if !continues(&body[i.min(end)]) {
                    count += 1;
                    start = i;
                }
            }
            Tok::Punct('(' | '[' | '{') => i = skip_group(body, i),
            _ => i += 1,
        }
    }
    if start < end {
        count += 1;
    }
    count
}

/// A statement that its block ends, without a `;`.
fn is_block_statement(first: &Token) -> bool {
    const KEYWORDS: &[&str] = &[
        "if", "match", "for", "while", "loop", "unsafe", "fn", "impl", "struct", "enum",
    ];
    first.is_punct('{') || first.ident().is_some_and(|word| KEYWORDS.contains(&word))
}

/// The token after a block goes on with the same statement (`} else {`, `}.method()`, `}?`).
fn continues(next: &Token) -> bool {
    next.is_ident("else") || next.is_punct('.') || next.is_punct('?') || next.is_punct(';')
}

/// The paths of `segments` parts and more (`crate::a::b::c`) in a function body: the line and the
/// text of each.
///
/// Not counted are the paths where `use` cannot help or already does: a `use` inside the body, an
/// attribute, and the code of a macro (`macro_rules!`, `quote!`), which may not rely on what its
/// caller has imported.
pub fn long_paths(body: &[Token], segments: usize) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < body.len() {
        if let Some(after) = skipped(body, i) {
            i = after;
            continue;
        }
        let Some(first) = body[i].ident() else {
            i += 1;
            continue;
        };
        let mut path = vec![first];
        let mut next = i + 1;
        while is_separator(body, next)
            && let Some(word) = body.get(next + 2).and_then(Token::ident)
        {
            path.push(word);
            next += 3;
        }
        if path.len() >= segments {
            out.push((body[i].line, path.join("::")));
        }
        i = next;
    }
    out
}

fn is_separator(toks: &[Token], i: usize) -> bool {
    toks.get(i).is_some_and(|t| t.is_punct(':')) && toks.get(i + 1).is_some_and(|t| t.is_punct(':'))
}

/// The index after the code at `toks[i]` whose paths are not counted ([`long_paths`]).
fn skipped(toks: &[Token], i: usize) -> Option<usize> {
    const CODE_MACROS: &[&str] = &[
        "macro_rules",
        "quote",
        "quote_spanned",
        "parse_quote",
        "parse_quote_spanned",
    ];
    let opens = |j: usize, c: char| toks.get(j).is_some_and(|t| t.is_punct(c));
    if toks[i].is_ident("use") {
        let end = toks[i..].iter().position(|t| t.is_punct(';'))?;
        return Some(i + end + 1);
    }
    if toks[i].is_punct('#') && opens(i + 1, '[') {
        return Some(skip_group(toks, i + 1));
    }
    if toks[i].ident().is_some_and(|w| CODE_MACROS.contains(&w)) && opens(i + 1, '!') {
        let group =
            (i + 2..toks.len()).find(|j| opens(*j, '{') || opens(*j, '(') || opens(*j, '['))?;
        return Some(skip_group(toks, group));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::tokenize;

    fn only(src: &str) -> (Vec<Token>, Function) {
        let toks = tokenize(src);
        let found = functions(&toks);
        assert_eq!(found.len(), 1, "{found:?}");
        let function = found[0].clone();
        (toks, function)
    }

    #[test]
    fn functions_with_a_body_and_not_declarations() {
        let toks = tokenize(
            "trait T { fn declared(&self) -> [u8; 2]; fn given(&self) {} }\n\
             fn generic<A: Fn() -> u8>(a: A) -> u8 where A: Copy { fn inner() {} a() }\n\
             type F = fn(u8) -> u8;",
        );
        let names: Vec<String> = functions(&toks).into_iter().map(|f| f.name).collect();
        assert_eq!(names, ["given", "generic", "inner"]);
    }

    #[test]
    fn comments_and_blank_lines_are_not_code() {
        let (toks, f) = only("fn f() {\n    // why\n    a();\n\n    let s = \"x\n\ny\"; b();\n}\n");
        // `{`, `a();`, the three lines of the string, `}`
        assert_eq!(code_lines(&toks[f.body]), 6);
    }

    #[test]
    fn a_blank_line_in_a_string_is_no_pause() {
        let text = "fn f() {\n    let s = \"x\n\ny\";\n    b();\n}\n";
        let lines: Vec<&str> = text.lines().collect();
        let (toks, f) = only(text);
        assert!(!has_blank_line(&toks[f.body], &lines));

        let text = "fn f() {\n    a();\n\n    // why\n    b();\n}\n";
        let lines: Vec<&str> = text.lines().collect();
        let (toks, f) = only(text);
        assert!(has_blank_line(&toks[f.body], &lines));
    }

    #[test]
    fn steps_are_the_statements_of_the_top_level() {
        let (toks, f) = only(
            "fn f() {
                let a = if x { 1; 2 } else { 3 };
                if a { b(); c(); } else { d(); }
                for x in y { e(); }
                match a { A => {} B => {} }
                let S { p, q } = s;
                match z { _ => 1 }.min(2);
                g(|| { h(); i() })
            }",
        );
        assert_eq!(steps(&toks[f.body]), 7);
    }

    #[test]
    fn long_paths_in_the_code_of_a_body() {
        let (toks, f) = only(
            "fn f() -> a::b::c::Out {
                use a::b::c::d;
                #[expect(a::b::c::lint)]
                let x = crate::a::b::c(1);
                let y = a::b::c;
                let z: Vec<k::l::m::N> = Vec::new();
                quote! { ::engine::a::b::c }
            }",
        );
        let found: Vec<String> = long_paths(&toks[f.body], 4)
            .into_iter()
            .map(|(_, path)| path)
            .collect();
        assert_eq!(found, ["crate::a::b::c", "k::l::m::N"]);
    }
}
