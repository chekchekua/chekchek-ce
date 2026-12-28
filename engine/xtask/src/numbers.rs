//! `cargo xtask numbers [--write]`: the numbers in the text of `ENGINEERING.md` against the tree.
//! The document says how many checks there are, how many long functions are left, how many tests
//! prove the program. Counted by hand, such numbers are wrong a week later.
//!
//! Every number stands between two pieces of its sentence ([`Number`]). A sentence that was
//! rewritten is an error, so a number never silently leaves the control. No test compares the values:
//! they change with every branch, and the maintainers refresh them before a release.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use crate::checks::{CHECKS, code_shape, saturate_marks};
use crate::rules::{Gate, RULES};
use crate::workspace::{self, Input};

const DOCUMENT: &str = "ENGINEERING.md";

/// A number of the document: what stands before it, what follows it, and its value now.
struct Number {
    before: &'static str,
    after: &'static str,
    now: String,
}

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    let write = match args {
        [] => false,
        [flag] if flag == "--write" => true,
        _ => return Err("numbers [--write]".into()),
    };
    let root = workspace::backend_root();
    let numbers = count(&root, &workspace::load(&root)?)?;

    let path = root.join(DOCUMENT);
    let mut text = std::fs::read_to_string(&path).map_err(|e| format!("{DOCUMENT}: {e}"))?;
    let mut changed = 0;
    for number in &numbers {
        let place = place_of(&text, number)?;
        let written = &text[place.clone()];
        let same = written == number.now;
        println!(
            "{}  {}{}{}",
            if same { "ok   " } else { "stale" },
            number.before,
            if same {
                number.now.clone()
            } else {
                format!("[{written} → {}]", number.now)
            },
            number.after
        );
        if !same {
            changed += 1;
            text.replace_range(place, &number.now);
        }
    }

    if write && changed > 0 {
        std::fs::write(&path, text).map_err(|e| format!("{DOCUMENT}: {e}"))?;
        println!("{DOCUMENT}: {changed} number(s) rewritten");
    }
    Ok(if write || changed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Where the number stands in the text.
fn place_of(text: &str, number: &Number) -> Result<std::ops::Range<usize>, String> {
    let sentence = || format!("«{}…{}»", number.before, number.after);
    let missing = || {
        format!(
            "{DOCUMENT}: no sentence {} (xtask/src/numbers.rs)",
            sentence()
        )
    };
    let end = text.find(number.after).ok_or_else(missing)?;
    let before = text[..end].rfind(number.before).ok_or_else(missing)?;
    let start = before + number.before.len();
    if end - start > 16 {
        return Err(missing());
    }
    Ok(start..end)
}

fn count(root: &Path, input: &Input) -> Result<Vec<Number>, String> {
    let not_everywhere = RULES
        .iter()
        .filter(|r| matches!(r.gate, Gate::AllBut(places) if !places.is_empty()))
        .count();
    let checks = CHECKS.len() + RULES.len();
    let long = code_shape::long_functions(input)?
        .iter()
        .filter(|(key, _)| key.ends_with(&format!(">{}", code_shape::LONG[0])))
        .filter_map(|(_, f)| f.count)
        .sum::<u64>();
    let marks = saturate_marks::marks(input)?
        .values()
        .filter_map(|f| f.count)
        .sum::<u64>();

    let tests = |folder: &str| rust_tests(&root.join(folder));
    let engine_lines = lines_in(&root.join("engine/crates/engine/src"))?;
    let flutter = root.join("engine/app/test");
    let number = |before, after, now| Number { before, after, now };
    let seal_cases = files(&root.join("engine/crates/engine-seal/tests"), "rs")?.len() as u64;
    let client_tests = flutter_tests(&flutter)?;
    let architecture_tests = flutter_tests(&flutter.join("architecture"))?;

    Ok(vec![
        number(
            "- **",
            " перевірок `check-deps` ще не охоплюють",
            format!("{not_everywhere} із {checks}"),
        ),
        number(
            "довгі функції:** понад ",
            " довші за 100 рядків",
            rounded_down(long, 50),
        ),
        number(
            "Пояснень `// saturate:` близько ",
            ", і не всі",
            rounded(marks, 100),
        ),
        number(
            "`engine` завеликий:** близько ",
            " тисяч рядків",
            rounded(engine_lines / 1000, 10),
        ),
        number("- **≈ ", " тестів Rust**", rounded(tests("")?, 100)),
        number(
            "- **≈ ",
            " тестів «не компілюється»**",
            rounded(seal_cases, 10),
        ),
        number("- **≈ ", " тестів Flutter**", rounded(client_tests, 100)),
        number(
            "з них ≈ ",
            " — архітектурні",
            rounded(architecture_tests, 50),
        ),
        number(
            "у зарплати понад ",
            " власних тестів",
            rounded_down(tests("modules/payroll")?, 50),
        ),
    ])
}

fn rounded(n: u64, step: u64) -> String {
    grouped((n + step / 2) / step * step)
}

fn rounded_down(n: u64, step: u64) -> String {
    grouped(n / step * step)
}

/// `5300` as `5 300`.
fn grouped(n: u64) -> String {
    if n < 1000 {
        return n.to_string();
    }
    format!("{} {:03}", grouped(n / 1000), n % 1000)
}

/// The `#[test]` functions under a folder.
fn rust_tests(folder: &Path) -> Result<u64, String> {
    let mut count = 0;
    for file in files(folder, "rs")? {
        let text = read(&file)?;
        count += text
            .lines()
            .filter(|l| l.trim_start().starts_with("#[test]"))
            .count();
    }
    Ok(count as u64)
}

fn flutter_tests(folder: &Path) -> Result<u64, String> {
    let mut count = 0;
    for file in files(folder, "dart")? {
        let text = read(&file)?;
        count += text
            .lines()
            .map(str::trim_start)
            .filter(|l| l.starts_with("test(") || l.starts_with("testWidgets("))
            .count();
    }
    Ok(count as u64)
}

fn lines_in(folder: &Path) -> Result<u64, String> {
    let mut lines = 0;
    for file in files(folder, "rs")? {
        lines += read(&file)?.lines().count();
    }
    Ok(lines as u64)
}

fn files(folder: &Path, extension: &str) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    workspace::walk_ext(folder, extension, &mut out)?;
    Ok(out)
}

fn read(file: &Path) -> Result<String, String> {
    std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_rounded_and_grouped() {
        assert_eq!(rounded(5279, 100), "5 300");
        assert_eq!(rounded_down(664, 50), "650");
        assert_eq!(grouped(1_005_020), "1 005 020");
    }

    /// Every sentence with a number is still in the document.
    #[test]
    fn every_number_has_its_sentence() {
        let root = workspace::backend_root();
        let text = std::fs::read_to_string(root.join(DOCUMENT)).unwrap();
        for number in count(&root, &Input::default()).unwrap() {
            place_of(&text, &number).unwrap();
        }
    }
}
