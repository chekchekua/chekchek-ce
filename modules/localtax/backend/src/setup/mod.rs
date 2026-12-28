//! Seeders of the module (the taxes, expense items and pollutants; the built-in versions of its
//! norms are the data file `norms/localtax.yaml`) and the builder of the print samples of its
//! documents.

pub mod samples;
pub mod seed;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::app::Seed;

use crate::documents;

pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<module_sdk_ledger::print::samples::Samples>(
        module_sdk_ledger::print::samples::sample(documents::TYPES, samples::build),
    );
    m.norms(crate::model::norms::NORM_DEFS);
    // Their built-in versions, compiled in.
    m.norm_data(module_sdk_ledger::norm_data!("norms/localtax.yaml"));
    for (catalog, code) in seed::predefined() {
        m.predefined(catalog, [code]);
    }
    m.seed(Seed::run("localtax.catalogs", seed::seed));
}
