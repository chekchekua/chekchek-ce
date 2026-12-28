//! What the module creates in a database: the seeders of the expense and income items for
//! write-offs and for the write-down to net realisable value ([`seed`]) and the builder of the
//! print samples ([`samples`]).

pub mod demo;
pub mod samples;
pub mod seed;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::app::Seed;
use module_sdk_ledger::rule_start::changed;
use module_sdk_ledger::stock::late_costs::RETURN_LATE_COSTS;

use crate::calculators::costing::EARLIER_YEAR_COVER;
use crate::calculators::inventory_off_balance::OFF_BALANCE_BY_COVER_DATE;

/// Registers the seeders, after the module's menu.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    for (catalog, code) in seed::predefined() {
        m.predefined(catalog, [code]);
    }
    m.seed(Seed::run("inventory.expense_items", seed::seed));
    m.seed(Seed::run(
        "inventory.free_return_items",
        seed::seed_free_returns,
    ));
    m.seed(Seed::run(
        "inventory.warranty_repair_item",
        seed::seed_warranty_repair,
    ));
    changed(m, &EARLIER_YEAR_COVER);
    changed(m, &RETURN_LATE_COSTS);
    changed(m, &OFF_BALANCE_BY_COVER_DATE);
    samples::register(m);
    demo::register(m);
}
