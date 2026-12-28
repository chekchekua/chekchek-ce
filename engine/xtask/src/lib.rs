//! `xtask`: the architecture lint of the backend (ce/engine/xtask/README.md). It contains the
//! ratcheted checks, the static rules and the tools of the author of a module. The crate is
//! standalone: it reads `cargo metadata` and the sources and never builds the application. It is a library as well as the command
//! `cargo xtask`, so that other tools in the repository can use the same checks.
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

pub mod checks;
// The contract of the modules: its names, its version (`cargo xtask contract`).
pub mod contract;
// Runs the checks and the rules (`cargo xtask check-deps`).
pub mod gate;
pub mod lexer;
// Measures the compiler rules.
pub mod lint_census;
// The files with the accepted places of the checks.
pub mod lists;
// The numbers in the text of ENGINEERING.md.
pub mod numbers;
// Tools for the author of a module: the manifests, the editions, a new module.
pub mod modules;
pub mod ratchet;
// The static rules: zero tolerance in the gate, no allowlists.
pub mod rules;
// The size, the steps and the paths of a function.
pub mod shape;
pub mod sweep;
/// The naming rule for tables. It is the very file of `store`, so the source checks read the same
/// rule that the declarations compile against.
#[path = "../../crates/store/src/table.rs"]
pub mod table;
pub mod workspace;
// The parts of the program with a list of their own.
pub mod zones;
