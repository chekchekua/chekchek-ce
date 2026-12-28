//! The module's seeder ([`seed`]). The builders of the print samples are in [`samples`].

pub(crate) mod contributions;
pub mod demo;
mod demo_policy;
pub mod samples;
mod samples_capital_tax;
mod samples_counts;
pub mod seed;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::app::Seed;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    for (catalog, code) in seed::predefined() {
        m.predefined(catalog, [code]);
    }
    m.seed(Seed::run("closing.catalog_items", seed::seed_catalog_items));
    m.seed(Seed::run(
        "closing.provision_items",
        seed::seed_provision_items,
    ));
    m.seed(Seed::run(
        "closing.bad_debt_items",
        seed::seed_bad_debt_items,
    ));
    m.norms(crate::model::norms::NORM_DEFS);
    // Their built-in versions, compiled in.
    m.norm_data(module_sdk_ledger::norm_data!("norms/closing.yaml"));
    samples::register(m);
    samples_counts::register(m);
    demo::register(m);
}
