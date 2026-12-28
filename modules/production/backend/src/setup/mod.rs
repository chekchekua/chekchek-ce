//! What the module creates in a database: the seeder of its cost articles ([`seed`]) and the
//! builder of the print samples ([`samples`]).

pub mod demo;
pub mod samples;
pub mod seed;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::app::Seed;

/// Registers the seeders and the builder of the print samples.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    for (catalog, code) in seed::predefined() {
        m.predefined(catalog, [code]);
    }
    m.seed(Seed::run("production.expense_items", seed::seed));
    // Sample documents for `ledgerd print-samples`.
    m.contribute::<module_sdk_ledger::print::samples::Samples>(
        module_sdk_ledger::print::samples::sample(crate::documents::TYPES, samples::build_samples),
    );
    demo::register(m);
}
