//! What the module creates in a database: the seeder of the items it posts with ([`seed`]), the
//! print sample builders ([`samples`], [`samples_capital`]) and the dividends of the demo template
//! `demo_it_diia` ([`demo`]).

mod demo;
pub mod samples;
mod samples_capital;
pub mod seed;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::app::Seed;
use module_sdk_ledger::print::samples::{Samples, sample};

use crate::model::changed_rules;
use crate::model::norms::NORM_DEFS;

/// Registers the builder of the print samples and the seeder.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<Samples>(sample(samples::TYPES, samples::build));
    m.contribute::<Samples>(sample(samples_capital::TYPES, samples_capital::build));
    for (catalog, code) in seed::predefined() {
        m.predefined(catalog, [code]);
    }
    m.seed(Seed::run("finance.items", seed::seed));
    changed_rules::register(m);
    m.norms(seed::DIVIDEND_RATE_DEFS);
    m.norms(NORM_DEFS);
    // Their built-in versions, compiled in.
    m.norm_data(module_sdk_ledger::norm_data!("norms/finance.yaml"));
    demo::register(m);
}
