//! `cargo xtask`: the commands of the architecture lint of the backend (the library `xtask`,
//! engine/xtask/README.md).
#![allow(
    clippy::wildcard_enum_match_arm,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::as_conversions,
    clippy::string_slice,
    clippy::panic,
    clippy::let_underscore_must_use,
    reason = "a developer tool, not the product: it reads the sources and stops with a message, `_ =>` matches the open enums of the lexer and `serde_json`"
)]

use std::path::Path;
use std::process::{Command, ExitCode};

use xtask::{gate, lint_census, lists, numbers, rules, sweep, workspace};

const USAGE: &str = "\
cargo xtask — architecture lint of the backend (engine/xtask/README.md)

USAGE:
    cargo xtask check-deps [CHECK…]           all checks (or the named ones) against the ratchet
    cargo xtask check-deps --verbose          … listing every location of a failing key
    cargo xtask check-deps --timings          … with the time of every check
    cargo xtask check-deps --module <DIR>     an extension in DIR, also outside the workspace:
                                              tier `extension`, only module-sdk
    cargo xtask check-deps --write-allowlists [CHECK…]
                                              rewrite the lists from the tree; most only lower:
                                              a growth needs <CHECK>_ALLOW_GROWTH='why'
    cargo xtask places <CHECK|RULE> [<path>]  every place it finds under the path, also accepted
    cargo xtask numbers [--write]             the numbers in the text of ENGINEERING.md
    cargo xtask modules list|check|locate|sync|new
                                              the tools of the author of a module: module.toml,
                                              the modules of the editions, a new module from a
                                              template (cargo xtask modules help)
    cargo xtask contract [--write]            the contract of the modules: its version, its names,
                                              the modules not on it yet (--write: SURFACE.txt)
    cargo xtask rules [--verbose] [RULE…]     the static rules by place: in the gate
                                              (zero tolerance) or reported until the named package
                                              converts the place (--verbose: every location)
    cargo xtask lint-census [--all-targets] [--crate <c>]… [--lint <a,b>] [--locations] [--from <json>]
                                              count the places of the compiler rules (deny in
                                              [workspace.lints]) per crate: one clippy
                                              run with -W for each, or saved messages; --crate
                                              repeats or takes a,b";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("xtask: {e}");
            ExitCode::from(2)
        }
    }
}

fn run(args: &[String]) -> Result<ExitCode, String> {
    let Some((cmd, rest)) = args.split_first() else {
        println!("{USAGE}\n\n{}", gate::names());
        return Ok(ExitCode::SUCCESS);
    };
    match cmd.as_str() {
        "check-deps" => gate::run(rest),
        "places" => gate::places(rest),
        "numbers" => numbers::run(rest),
        // A step of the build scripts of the maintainers: it reads folders this repository does not
        // have, so the help does not offer it.
        "sweep" => sweep::run(rest),
        "lint-census" => lint_census::run(rest),
        "rules" => rules_report(rest),
        "modules" => xtask::modules::run(rest),
        "contract" => contract_command(rest),
        "help" | "--help" | "-h" => {
            println!("{USAGE}\n\n{}", gate::names());
            Ok(ExitCode::SUCCESS)
        }
        other => match workspace::private_workspace(&workspace::backend_root()) {
            Some(private) => hand_over(&private, args),
            None => Err(format!("unknown command `{other}`\n\n{USAGE}")),
        },
    }
}

/// Runs a command that the source repository adds to these: it lies in the tool `xtask-private` of
/// the private workspace, and a script calls all of them as `cargo xtask <command>`.
fn hand_over(private: &Path, args: &[String]) -> Result<ExitCode, String> {
    let status = Command::new("cargo")
        .args(["run", "-q", "-p", "xtask-private", "--"])
        .args(args)
        .current_dir(private)
        .status()
        .map_err(|e| format!("cargo run -p xtask-private: {e}"))?;

    let code = status.code().and_then(|code| u8::try_from(code).ok());
    Ok(code.map_or(ExitCode::FAILURE, ExitCode::from))
}

/// `cargo xtask contract`: the state of the contract; with `--write`, the list of its names from
/// the sources, unless the change needs another version or a line of the changelog.
fn contract_command(args: &[String]) -> Result<ExitCode, String> {
    let write = match args {
        [] => false,
        [flag] if flag == "--write" => true,
        _ => {
            return Err(format!(
                "contract: unexpected arguments {args:?}\n\n{USAGE}"
            ));
        }
    };
    let root = workspace::backend_root();
    let contract = xtask::contract::load(&root)?.ok_or("no module-sdk-ledger in this tree")?;
    let verdict = xtask::contract::judge(&contract);
    for (what, why) in &verdict.problems {
        println!("FAIL  {what}: {why}");
    }
    let names = &verdict.next.names;
    let ledger = names
        .keys()
        .filter(|n| n.starts_with("module_sdk_ledger::"))
        .count();
    println!(
        "contract {} (released {}): {ledger} names of module-sdk-ledger, {} of module-sdk",
        verdict.next.version,
        verdict.next.released,
        names.len() - ledger
    );
    if !verdict.problems.is_empty() {
        return Ok(ExitCode::FAILURE);
    }
    if write && verdict.next != contract.surface {
        let path = root.join(xtask::contract::SURFACE_FILE);
        std::fs::write(&path, verdict.next.render())
            .map_err(|e| format!("{}: {e}", path.display()))?;
        println!("wrote ce/{}", xtask::contract::SURFACE_FILE);
    }
    Ok(ExitCode::SUCCESS)
}

/// `cargo xtask rules`: the measurement of the static rules by place.
fn rules_report(args: &[String]) -> Result<ExitCode, String> {
    let mut verbose = false;
    let mut selected: Vec<&'static rules::Rule> = Vec::new();
    for a in args {
        if a == "--verbose" {
            verbose = true;
        } else {
            selected.push(rules::find(a).ok_or_else(|| format!("unknown rule `{a}`\n\n{USAGE}"))?);
        }
    }
    if selected.is_empty() {
        selected = rules::RULES.iter().collect();
    }
    let input = workspace::load(&workspace::backend_root())?;
    let mut failed = false;
    for rule in selected {
        let outcome = rules::evaluate(rule.gate, (rule.run)(&input));
        let total = outcome.failed.len() + outcome.reported_count();
        println!("{} ({}): {total} violation(s)", rule.name, rule.guarantee);
        println!("  {}", lists::wrap(rule.about, 94).replace('\n', "\n  "));
        println!("  in the gate: {}", outcome.failed.len());
        for v in &outcome.failed {
            println!(
                "    {}:{} {}  ({})",
                v.path,
                v.line,
                v.what,
                rules::zone_of(&v.path)
            );
        }
        if let rules::Gate::AllBut(pending) = rule.gate {
            for p in pending {
                let found = outcome.reported.get(p.place).map_or(&[][..], Vec::as_slice);
                println!("  {:>5}  {}  — {}", found.len(), p.place, p.by);
                if verbose {
                    for v in found {
                        println!("           {}:{} {}", v.path, v.line, v.what);
                    }
                }
            }
        }
        for p in &outcome.stale {
            println!(
                "  STALE {} — no violation left: remove the pending place",
                p.place
            );
        }
        failed |= !outcome.ok();
    }
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}
