//! Module setup: the seeders in the order they are applied to a new database (`sys_core_seeders`,
//! kept in existing databases), the module's seeding functions ([`seed`]) and the sample documents
//! for the print samples (`ledgerd print-samples`).

pub mod demo;
pub mod samples;
pub mod samples_f5;
pub mod samples_on_demand;
pub mod samples_orders;
pub mod seed;
pub mod vacation_reserve;
pub mod wizard;

use module_sdk_ledger::app::Seed;
use module_sdk_ledger::prelude::*;

use crate::payroll::model::catalogs::accrual_kind::standard;

/// Registers the seeders and the builders of the print samples.
pub fn register(m: &mut ModuleBuilder<'_>) {
    // The payroll's legal norms (the core declares only those that several areas read) and the
    // module's parameters.
    m.norms(crate::payroll::model::norms::DEFS);

    // The module's built-in norm versions, compiled in.
    m.norm_data(module_sdk_ledger::norm_data!("norms/payroll.yaml"));

    // The norms for suspending an employment contract and for military call-up. Their built-in
    // versions are in the HR data file `norms/hr.yaml`, which the HR model registers
    // (`hr::model::register`).
    m.norms(crate::hr::documents::suspension::norms::DEFS);
    m.norms(crate::hr::documents::military_call_up::norms::DEFS);

    // The default work schedules of a new organization with employees.
    m.setup_step(wizard::WorkSchedulesStep);
    m.setup_step(vacation_reserve::VacationReserveOpening);

    // The predefined items the module seeds: the П-5 codes, the expense items for civil-law fees
    // and for the Дія Сіті surcharge, and the counterparty «Пенсійний фонд України».
    m.predefined(
        crate::hr::model::catalogs::time_code::TIME_CODE,
        crate::hr::model::catalogs::time_code::CODES
            .iter()
            .map(|c| c.letter),
    );
    m.predefined(
        <module_sdk_ledger::kinds::ExpenseItem as module_sdk_ledger::typed::Kind>::CODE,
        [
            crate::payroll::documents::gph_act::GPH_EXPENSE_ITEM,
            crate::payroll::domain::diia_decisions::SURCHARGE_EXPENSE_ITEM,
        ],
    );
    for (catalog, code) in standard::predefined() {
        m.predefined(catalog, [code]);
    }
    m.predefined(
        <module_sdk_ledger::kinds::Counterparty as module_sdk_ledger::typed::Kind>::CODE,
        [crate::payroll::documents::payroll_accrual::PFU_CODE],
    );
    m.seed(Seed::run(
        "payroll.time_codes_489",
        crate::hr::model::catalogs::time_code::seed,
    ));
    m.seed(Seed::run(
        "payroll.work_schedules_default",
        crate::hr::model::catalogs::work_schedule::seed_defaults,
    ));
    m.seed(Seed::run("payroll.catalogs", seed::seed));
    crate::model::changed_rules::register(m);
    m.seed(Seed::run(
        "payroll.accrual_kinds_allowance_evening_gig_break",
        standard::seed_kinds,
    ));
    m.seed(Seed::run(
        "payroll.accrual_kind_piece_work",
        standard::seed_kinds,
    ));
    m.seed(Seed::run(
        "payroll.accrual_kinds_burial_aid_gift",
        standard::seed_kinds,
    ));
    m.seed(Seed::run(
        "payroll.accrual_kind_sales_commission",
        standard::seed_kinds,
    ));
    m.seed(Seed::run(
        "payroll.accrual_kind_royalty",
        standard::seed_kinds,
    ));
    m.seed(Seed::run(
        "payroll.accrual_kinds_insurance",
        standard::seed_kinds,
    ));
    m.seed(Seed::run(
        "payroll.accrual_kind_work_conditions",
        standard::seed_kinds,
    ));

    // Sample documents for `ledgerd print-samples`.
    m.contribute::<::module_sdk_ledger::print::samples::Samples>(
        ::module_sdk_ledger::print::samples::sample(samples::TYPES, samples::build),
    );
    m.contribute::<::module_sdk_ledger::print::samples::Samples>(
        ::module_sdk_ledger::print::samples::sample(samples_f5::TYPES, samples_f5::build),
    );
    samples_orders::register(m);
    demo::register(m);
}
