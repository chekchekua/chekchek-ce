//! The kinds of product a database starts with ([`kinds`]) and the sample of the print form
//! ([`samples`]).

mod kinds;
mod samples;

use module_sdk_ledger::ModuleBuilder;

/// Registers the seed and the sample.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    kinds::register(m);
    samples::register(m);
}
