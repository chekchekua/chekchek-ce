//! `cargo xtask check-deps`: runs the checks and the static rules over the tree, compares the
//! findings of the checks with their lists ([`crate::lists`]) and says what to do about each
//! difference. With `--write-allowlists` it rewrites the lists instead, and a list that only
//! shrinks stays as it was where the tree got worse.

use std::path::Path;
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::checks::{self, CHECKS, Check};
use crate::lists::Lists;
use crate::ratchet::{self, Findings};
use crate::rules::{self, RULES, Rule, Violation};
use crate::workspace;

/// How many places of a failing key are shown without `--verbose`.
const SHOWN_PLACES: usize = 20;

/// The checks run on a few threads: the machine is shared by several builds.
const THREADS: usize = 4;

struct Options {
    write: bool,
    timings: bool,
    max_places: usize,
    checks: Vec<&'static Check>,
    rules: Vec<&'static Rule>,
}

pub fn run(args: &[String]) -> Result<ExitCode, String> {
    if let [flag, dir] = args
        && flag == "--module"
    {
        return check_module(Path::new(dir));
    }
    let options = parse(args)?;
    let root = workspace::backend_root();

    let started = Instant::now();
    let input = workspace::load(&root)?;
    let loaded = started.elapsed();
    let checked = in_parallel(&options.checks, |check| (check.run)(&input));
    let ruled = in_parallel(&options.rules, |rule| (rule.run)(&input));

    if options.timings {
        print_timings(loaded, &options, &checked, &ruled);
    }
    let mut failed = Vec::new();
    for (check, (findings, _)) in options.checks.iter().zip(checked) {
        let findings = findings.map_err(|e| format!("check `{}`: {e}", check.name))?;
        let lists = Lists::read(&root, check, &input)?;
        if options.write {
            write_lists(check, &lists, findings)?;
        } else if !compare(check, &lists, &findings, options.max_places) {
            failed.push(check.name);
        }
    }
    if options.write {
        // The static rules have no lists to write.
        return Ok(ExitCode::SUCCESS);
    }
    for (rule, (violations, _)) in options.rules.iter().zip(ruled) {
        if !judge(rule, violations, options.max_places) {
            failed.push(rule.name);
        }
    }
    Ok(conclude(&failed))
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        write: false,
        timings: false,
        max_places: SHOWN_PLACES,
        checks: Vec::new(),
        rules: Vec::new(),
    };
    for arg in args {
        match arg.as_str() {
            "--write-allowlists" => options.write = true,
            "--verbose" => options.max_places = usize::MAX,
            "--timings" => options.timings = true,
            name => match (rules::find(name), checks::find(name)) {
                (Some(rule), _) => options.rules.push(rule),
                (None, Some(check)) => options.checks.push(check),
                (None, None) => return Err(unknown(name)),
            },
        }
    }

    if options.checks.is_empty() && options.rules.is_empty() {
        options.checks = CHECKS.iter().collect();
        options.rules = RULES.iter().collect();
    }
    Ok(options)
}

fn unknown(name: &str) -> String {
    format!("unknown check or rule `{name}`\n\n{}", names())
}

/// The names of the checks and the rules, for the help.
pub fn names() -> String {
    let checks: Vec<&str> = CHECKS.iter().map(|c| c.name).collect();
    let rules: Vec<&str> = RULES.iter().map(|r| r.name).collect();
    format!(
        "CHECKS (with lists that only shrink):\n    {}\n\nRULES (zero tolerance, no lists):\n    {}",
        crate::lists::wrap(&checks.join(", "), 90).replace('\n', "\n    "),
        crate::lists::wrap(&rules.join(", "), 90).replace('\n', "\n    ")
    )
}

/// Runs a job for every item on [`THREADS`] threads; the results are in the order of the items,
/// each with its time.
fn in_parallel<T: Sync, R: Send>(items: &[T], job: impl Fn(&T) -> R + Sync) -> Vec<(R, Duration)> {
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, R, Duration)>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..THREADS.min(items.len()) {
            scope.spawn(|| {
                while let Some((at, item)) = {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    items.get(at).map(|item| (at, item))
                } {
                    let started = Instant::now();
                    let result = job(item);
                    let time = started.elapsed();
                    done.lock().unwrap().push((at, result, time));
                }
            });
        }
    });

    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|(at, _, _)| *at);
    done.into_iter().map(|(_, r, time)| (r, time)).collect()
}

fn print_timings(
    loaded: Duration,
    options: &Options,
    checked: &[(Result<Findings, String>, Duration)],
    ruled: &[(Vec<Violation>, Duration)],
) {
    let checks = options.checks.iter().map(|c| c.name);
    let rules = options.rules.iter().map(|r| r.name);
    let times = checked
        .iter()
        .map(|(_, t)| *t)
        .chain(ruled.iter().map(|(_, t)| *t));
    let mut all: Vec<(&str, Duration)> = checks.chain(rules).zip(times).collect();
    all.push(("(reading the sources)", loaded));
    all.sort_by_key(|(_, time)| std::cmp::Reverse(*time));

    for (name, time) in all {
        println!("time  {:>7} ms  {name}", time.as_millis());
    }
}

/// `check-deps --module <dir>`: the crates of an extension in `dir`, inside the workspace or
/// outside it ([`crate::modules::extension_findings`]).
fn check_module(dir: &Path) -> Result<ExitCode, String> {
    let (findings, crates) = crate::modules::extension_findings(&workspace::backend_root(), dir)?;
    if findings.is_empty() {
        println!(
            "ok    module {}: {crates} crate(s) of an extension",
            dir.display()
        );
        return Ok(ExitCode::SUCCESS);
    }
    for (key, at) in &findings {
        println!("FAIL  module {key}  ({})", at.at.join(", "));
    }
    Ok(ExitCode::FAILURE)
}

// ---- the lists ----

fn write_lists(check: &Check, lists: &Lists, findings: Findings) -> Result<(), String> {
    let before = lists.allow.len();
    let old = lists.allow.clone();
    let growth = check
        .growth_env
        .and_then(|env| std::env::var(env).ok())
        .filter(|why| !why.trim().is_empty());

    let (findings, old, held) = match check.growth_env {
        // The first list is written as the tree is; after that it only shrinks.
        _ if lists.is_new() => (findings, old, Vec::new()),
        None if ratchet::SCHEDULES.contains(&check.name) => {
            ratchet::shrink_only(findings, old, None)
        }
        None => (findings, old, Vec::new()),
        Some(_) if check.zoned() => ratchet::shrink_zones(findings, old, growth.as_deref()),
        Some(_) => ratchet::shrink_only(findings, old, growth.as_deref()),
    };
    for key in &held {
        match check.growth_env {
            Some(env) => println!(
                "held  {:<12} {key}: grew — not written; remove the violation (a silent fallback: \
                 or mark it `// saturate: <why>`), or set {env}='why'",
                check.name
            ),
            None => println!(
                "held  {:<12} {key}: not written — the list only shrinks",
                check.name
            ),
        }
    }

    // A key of a crate that is already converted in full (zero tolerance) is never written.
    let (findings, converted): (Findings, Findings) = findings
        .into_iter()
        .partition(|(key, _)| ratchet::zero_zone_of(check.name, key).is_none());
    for key in converted.keys() {
        println!(
            "held  {:<12} {key}: a crate with zero tolerance — fix the place or declare it at its \
             owner",
            check.name
        );
    }

    let after = findings.len();
    lists.write(findings, &old)?;
    println!("wrote {:<12} {after} entries (were {before})", check.name);
    Ok(())
}

/// Compares the findings with the lists and prints the outcome; `false` when the check fails.
fn compare(check: &Check, lists: &Lists, findings: &Findings, max_places: usize) -> bool {
    let converted: Vec<(&String, &'static str)> = lists
        .allow
        .keys()
        .filter_map(|key| ratchet::zero_zone_of(check.name, key).map(|by| (key, by)))
        .collect();
    if !converted.is_empty() {
        println!(
            "FAIL  {:<12} {} entry(ies) of crates with zero tolerance",
            check.name,
            converted.len()
        );
        for (key, by) in &converted {
            println!(
                "      {}: `{key}` — the crate is in the zone `{by}` of zero tolerance: no allowlist \
                 entry; fix the place or declare it at its owner",
                lists.shown_file_of(key)
            );
        }
        return false;
    }

    let problems = ratchet::compare(findings, &lists.allow);
    if problems.is_empty() {
        println!(
            "ok    {:<12} {}",
            check.name,
            accepted(findings, check.zoned())
        );
        return true;
    }
    println!("FAIL  {:<12} {} problem(s)", check.name, problems.len());
    for problem in &problems {
        let file = lists.shown_file_of(problem.key());
        for line in ratchet::describe(problem, &file, max_places) {
            println!("{line}");
        }
    }
    false
}

fn accepted(findings: &Findings, zoned: bool) -> String {
    if !zoned {
        return format!("{} accepted violations", findings.len());
    }
    let places: u64 = findings.values().filter_map(|f| f.count).sum();
    format!("{places} accepted places in {} entries", findings.len())
}

// ---- the static rules ----

/// Prints the outcome of a rule; `false` when it fails.
fn judge(rule: &Rule, violations: Vec<Violation>, max_places: usize) -> bool {
    let outcome = rules::evaluate(rule.gate, violations);
    if outcome.ok() {
        let reported = outcome.reported_count();
        if reported == 0 {
            println!(
                "ok    {:<12} 0 violations, in the gate everywhere",
                rule.name
            );
        } else {
            println!(
                "ok    {:<12} 0 in the gate; {reported} reported in {} places not converted yet \
                 (cargo xtask rules {})",
                rule.name,
                outcome.reported.len(),
                rule.name
            );
        }
        return true;
    }

    println!(
        "FAIL  {:<12} {} violation(s) in the gate, {} stale pending place(s)",
        rule.name,
        outcome.failed.len(),
        outcome.stale.len()
    );
    for v in outcome.failed.iter().take(max_places) {
        println!("      {}:{} {}", v.path, v.line, v.what);
    }
    if outcome.failed.len() > max_places {
        println!(
            "      … {} more (--verbose)",
            outcome.failed.len() - max_places
        );
    }
    for p in &outcome.stale {
        println!(
            "      STALE {}: no violation left — remove the pending place from \
             engine/xtask/src/rules (converted — {}; the rule is in the gate there)",
            p.place, p.by
        );
    }
    false
}

fn conclude(failed: &[&str]) -> ExitCode {
    if failed.is_empty() {
        return ExitCode::SUCCESS;
    }
    println!(
        "\ncheck-deps failed: {}.\n\
         NEW/GREW: the change crosses a boundary — remove the violation.\n\
         STALE/LOWER: a violation was burnt down — run `cargo xtask check-deps \
         --write-allowlists` and commit the shorter allowlist.",
        failed.join(", ")
    );
    ExitCode::FAILURE
}

// ---- the places ----

/// `cargo xtask places <check|rule> [<path>]`: every place that the check or the rule finds, also
/// the accepted ones, in the files under the path (`ce/` may be left out).
pub fn places(args: &[String]) -> Result<ExitCode, String> {
    let (name, under) = match args {
        [name] => (name, ""),
        [name, path] => (name, path.strip_prefix("ce/").unwrap_or(path)),
        _ => return Err("places <check|rule> [<path>]".into()),
    };
    let check = checks::find(name);
    let rule = rules::find(name);
    if check.is_none() && rule.is_none() {
        return Err(unknown(name));
    }

    let input = workspace::load(&workspace::backend_root())?;
    let mut places: Vec<String> = Vec::new();
    if let Some(check) = check {
        places.extend((check.run)(&input)?.into_values().flat_map(|f| f.at));
    }
    if let Some(rule) = rule {
        let found = (rule.run)(&input);
        places.extend(
            found
                .iter()
                .map(|v| format!("{}:{} {}", v.path, v.line, v.what)),
        );
    }
    places.retain(|place| place.starts_with(under));
    places.sort();

    for place in &places {
        println!("{place}");
    }
    println!("{} place(s)", places.len());
    Ok(ExitCode::SUCCESS)
}
