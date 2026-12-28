//! `long-functions`, `dense-functions`, `long-paths`: the shape of the production code of every
//! crate, so that a function reads as named steps (engine/docs/functions.md).
//! Each has a list by zone ([`crate::zones`]) that only shrinks.
//!
//! - `long-functions`: the body has over [`LONG`] lines of code. A function counts once for every
//!   size of the scale it exceeds, so one that is already long cannot grow to the next size.
//! - `dense-functions`: the body has [`DENSE_LINES`] lines of code and [`DENSE_STEPS`] steps or
//!   more, and no blank line anywhere.
//! - `long-paths`: a path of [`PATH_SEGMENTS`] parts or more in a body (`crate::a::b::c()`): a `use`
//!   at the top of the file shortens it.
//!
//! **The limits.** 100 lines are the default of `clippy::too_many_lines`, which counts the same way
//! but has no list that shrinks. The limit of the dense functions is measured: rust-analyzer,
//! ruff, typst and hyperswitch separate the steps by a blank line in at least 95 % of the functions
//! of 40 lines and 5 steps (in 158 of 3 791 there is none). At 30 lines or at 3 steps it is up to
//! 12 %: a short function or one big `match` needs no pause, and a rule there would only annoy.

use crate::ratchet::{Findings, count};
use crate::shape::{self, Function};
use crate::workspace::{Input, Unit};

/// The sizes of a long function, in lines of code. The first is the limit.
pub const LONG: [u32; 3] = [100, 200, 400];

pub const DENSE_LINES: u32 = 40;
pub const DENSE_STEPS: usize = 5;

pub const PATH_SEGMENTS: usize = 4;

/// The crates that only hold tests: their long tables of expected values are data.
const TEST_CRATES: &[&str] = &["engine-seal", "golden-tests"];

pub fn long_functions(input: &Input) -> Result<Findings, String> {
    let mut found = Findings::new();
    for (unit, function) in functions(input) {
        let lines = shape::code_lines(&unit.code[function.body.clone()]);
        for size in LONG.into_iter().filter(|size| lines > *size) {
            let place = place(unit, &function, &format!("{lines} lines"));
            count(&mut found, format!("{} >{size}", unit.path), place);
        }
    }
    Ok(found)
}

pub fn dense_functions(input: &Input) -> Result<Findings, String> {
    let mut found = Findings::new();
    for unit in units(input) {
        let lines: Vec<&str> = unit.text.lines().collect();
        for function in shape::functions(&unit.code) {
            let body = &unit.code[function.body.clone()];
            let size = shape::code_lines(body);
            let steps = shape::steps(body);
            let large = size >= DENSE_LINES && steps >= DENSE_STEPS;

            if large && !shape::has_blank_line(body, &lines) {
                let place = place(unit, &function, &format!("{size} lines, {steps} steps"));
                count(&mut found, &unit.path, place);
            }
        }
    }
    Ok(found)
}

pub fn long_paths(input: &Input) -> Result<Findings, String> {
    let mut found = Findings::new();
    for unit in units(input) {
        let functions = shape::functions(&unit.code);
        // The tokens of a function inside another one belong to both bodies.
        let mut read_to = 0;
        for function in functions {
            let body = function.body.start.max(read_to)..function.body.end;
            if body.is_empty() {
                continue;
            }
            read_to = body.end;
            for (line, path) in shape::long_paths(&unit.code[body], PATH_SEGMENTS) {
                count(
                    &mut found,
                    &unit.path,
                    format!("{}:{line} {path}", unit.path),
                );
            }
        }
    }
    Ok(found)
}

fn units(input: &Input) -> impl Iterator<Item = &Unit> {
    input
        .sources
        .iter()
        .chain(&input.extra_sources)
        .filter(|(krate, _)| !TEST_CRATES.contains(&krate.as_str()))
        .flat_map(|(_, units)| units)
}

fn functions(input: &Input) -> impl Iterator<Item = (&Unit, Function)> {
    units(input).flat_map(|unit| {
        shape::functions(&unit.code)
            .into_iter()
            .map(move |function| (unit, function))
    })
}

fn place(unit: &Unit, function: &Function, size: &str) -> String {
    format!(
        "{}:{} fn {}: {size}",
        unit.path, function.line, function.name
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::fake;

    const PATH: &str = "modules/x/backend/src/a.rs";

    fn input(src: &str) -> Input {
        fake::input(&[("mod-x", PATH, src)])
    }

    fn body(lines: usize) -> String {
        "    a();\n".repeat(lines)
    }

    fn counts(found: Findings) -> Vec<(String, u64)> {
        found
            .into_iter()
            .map(|(key, f)| (key, f.count.unwrap()))
            .collect()
    }

    #[test]
    fn a_long_function_counts_at_every_size_it_exceeds() {
        // The two braces are lines of the body.
        let src = format!(
            "fn fits() {{\n{}}}\nfn long() {{\n{}}}\nfn huge() {{\n{}}}\n",
            body(98),
            body(99),
            body(199)
        );
        let found = long_functions(&input(&src)).unwrap();

        assert_eq!(
            counts(found),
            [(format!("{PATH} >100"), 2), (format!("{PATH} >200"), 1)]
        );
    }

    #[test]
    fn a_dense_function_has_size_steps_and_no_blank_line() {
        let one_step = format!("fn table() {{\n    vec![\n{}    ]\n}}\n", "1,\n".repeat(50));
        let small = format!("fn small() {{\n{}}}\n", body(37));
        let paused = format!("fn paused() {{\n{}\n{}}}\n", body(20), body(20));
        let dense = format!("fn dense() {{\n{}}}\n", body(38));
        let src = [one_step, small, paused, dense].concat();

        let found = dense_functions(&input(&src)).unwrap();

        assert_eq!(found[PATH].count, Some(1));
        assert!(
            found[PATH].at[0].ends_with("fn dense: 40 lines, 38 steps"),
            "{:?}",
            found[PATH].at
        );
    }

    #[test]
    fn a_path_of_an_inner_function_counts_once() {
        let src = "fn f() { a::b::c::d(); fn g() { e::f::g::h(); } i::j::k::l(); }";
        let found = long_paths(&input(src)).unwrap();
        assert_eq!(found[PATH].count, Some(3), "{:?}", found[PATH].at);
    }

    #[test]
    fn a_crate_of_tests_is_not_read() {
        let src = format!("fn long() {{\n{}}}\n", body(120));
        let input = fake::input(&[("engine-seal", "engine/crates/engine-seal/src/a.rs", &src)]);
        assert!(long_functions(&input).unwrap().is_empty());
        assert!(dense_functions(&input).unwrap().is_empty());
    }
}
