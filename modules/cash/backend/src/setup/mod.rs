//! What the module creates in a database: the catalog items its documents use by default and the
//! payee details of the base taxes ([`seed`]), and the norms of the legislation ([`norms`]).

pub mod demo;
pub mod norms;
pub mod samples;
pub mod seed;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::app::Seed;
use module_sdk_ledger::cash::treasury;

/// Registers the seeders.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.predefined(
        <module_sdk_ledger::kinds::ExpenseItem as module_sdk_ledger::typed::Kind>::CODE,
        seed::EXPENSE_ITEMS,
    );
    m.seed(Seed::run("cash.items", seed::seed));
    // Runs once per revision, so that a database seeded earlier gets the military levy accounts.
    m.seed(
        Seed::revised(
            "cash.tax_payees",
            |_| seed::TAX_PAYEES_REVISION.to_string(),
            seed::seed_tax_payees,
        )
        // Runs once more when a database made without the reference data pack gets the accounts.
        .reading(&[treasury::TREASURY_SET.code]),
    );
    m.norms(norms::NORM_DEFS);
    // Their built-in versions, compiled in.
    m.norm_data(module_sdk_ledger::norm_data!("norms/cash.yaml"));
    demo::register(m);
}
