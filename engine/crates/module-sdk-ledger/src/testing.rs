//! The harness of the tests: the feature `test-stubs`, only in `[dev-dependencies]`

// surface: A finding of a declaration check
pub use engine::platform::declare::Finding;
// surface: A point a manifest names (`Manifest::requires`, `Manifest::uses`, `Manifest::gathers`)
pub use engine::platform::manifest::PointRef;
// surface: Amount helper: `amount("10.50")`
pub use engine::testing::amount;
// surface: Copies the database of a test, which is in memory, into a new file
pub use engine::testing::copy_base;
// surface: Date helper: `date("2026-03-15")`
pub use engine::testing::date;
// surface: A diagnostic with any string code, for testing code that reads diagnostics (grouping the
// days of a limit, the rules of a set of forms)
pub use engine::testing::diagnostic;
// surface: Runs a test in a process of its own, for one that measures the whole process
pub use engine::testing::in_own_process;
// surface: The most memory the process took over what it held before `work`, in bytes, and the
// result of `work`
pub use engine::testing::peak_memory_of;
// surface: The raw write API of the books on `tx`
pub use engine::testing::raw;
// surface: A recorder built from its parts (`Recorder::of` takes a document), for tests of the
// write API that write rows of made-up recorders
pub use engine::testing::recorder;
// surface: Runs the closing step `step` the way the closing orchestrator does (the scope of the
// step, the read-only connection, its `StepCtx`
pub use engine::testing::run_closing_step;
// surface: Lifts the guard of the core tables (`write_guard`) for the statements that `f` prepares,
// for a test that damages a database on purpose
pub use engine::testing::unguarded;
// surface: The VAT rates on `date` from the built-in versions of the norm list `vat_rates` (the
// data file of the core, no database)
pub use engine::testing::vat_rates_on;
// surface: Runs `f` with the days of `key` open (`WriteCtx::with_period_key`: a month closing run
// in tests of a closing step or of the locked period)
pub use engine::testing::with_period_key;
// surface: A document type built from closures — handy for test-only document types
pub use engine::testing::FnDocument;
// surface: A test role set (`access::RoleSets`, the open version)
pub use engine::testing::RoleSetFixture;
// surface: JSON-RPC error as seen by the client
pub use engine::testing::RpcError;
// surface: In-memory application for tests
pub use engine::testing::TestApp;
// surface: Builder of a `TestApp`
pub use engine::testing::TestAppBuilder;
// surface: Reads a text or a flag from a JSON object without a label, for test assertions on a
// call's answer or a stored row
pub use engine::testing::TestFields;

/// The tables derived from the books, for the tests of a module that keeps one.
pub mod derived {
    // surface: The derived tables that a replay of the books does not reproduce
    pub use engine::storage::tiers::check_replays_base;
    // surface: Rebuilds every derived table from the books
    pub use engine::storage::tiers::rebuild_all;
}

/// The connection of the harness (`TestApp::conn`), for a test that reads a table as it is or
/// damages it. The code of a module reaches its tables only through [`own`](crate::own).
pub mod sql {
    // surface: The values of the parameters of a statement
    pub use rusqlite::params;
    // surface: The connection of the harness, in a signature
    pub use rusqlite::Connection;
    // surface: The error of a statement, for the type of a closure
    pub use rusqlite::Error;
    // surface: `optional()`: no row is `None`
    pub use rusqlite::OptionalExtension;
    // surface: The result of a statement
    pub use rusqlite::Result;
    // surface: A type a parameter takes, in a signature
    pub use rusqlite::ToSql;
}
