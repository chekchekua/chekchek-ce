//! Integration tests of the trade module: one test binary. The module runs alone on the core
//! (`module_sdk_ledger::testing::TestApp`), and every number is computed by hand from the norm the
//! test names.
//!
//! No module values the costing requests here, so an issue of goods is tested by its request
//! (item, quantity, accounts); the cost itself is the inventory module's. A payment is the test
//! document of [`support`], which books the first event as the money module does.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::as_conversions,
    clippy::wildcard_enum_match_arm,
    clippy::string_slice,
    clippy::let_underscore_must_use,
    reason = "test code (X1-c): a failed step stops the test with its message; the rules guard \
              the production code"
)]

mod adjustments;
mod print_languages;
mod purchases;
mod returns;
mod sales;
mod service_income;
mod settlements;
mod support;
