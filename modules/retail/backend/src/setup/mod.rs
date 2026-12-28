//! What the module creates in a database: the seeder of its reference data ([`seed`]), the step of
//! the «Нове підприємство» wizard ([`wizard`]) and the builder of the print samples ([`samples`]).

pub mod demo;
pub mod samples;
pub mod seed;
pub mod wizard;

use crate::calculators::retail_transfer_markup::MARKUP_BY_COVER_DATE;
use crate::documents::shortage_vat::SHORTAGE_VAT_BY_PURCHASE_COST;
use crate::model::excise::NORM_DEFS;
use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::app::Seed;
use module_sdk_ledger::rule_start::changed;

/// Registers the setup step, the seeder and the builder of the print samples.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.setup_step(wizard::RetailSetup);
    for (catalog, code) in seed::predefined() {
        m.predefined(catalog, [code]);
    }
    m.seed(Seed::run("retail.defaults", seed::seed_defaults));
    m.seed(Seed::run(
        "retail.payment_agent_fee",
        seed::seed_payment_agent_fee,
    ));
    m.seed(Seed::run("retail.cash_rounding", seed::seed_cash_rounding));
    m.seed(Seed::run("retail.excise", seed::seed_excise));
    m.norms(NORM_DEFS);
    m.norm_data(module_sdk_ledger::norm_data!("norms/retail.yaml"));
    changed(m, &MARKUP_BY_COVER_DATE);
    changed(m, &SHORTAGE_VAT_BY_PURCHASE_COST);
    samples::register(m);
    demo::register(m);
}
