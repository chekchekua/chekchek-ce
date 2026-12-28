pub mod diia_city_check;
pub mod payroll_check;
pub mod payroll_vacation_reserve;
pub mod print;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::closing::document;
use module_sdk_ledger::print::samples;

/// Registers the closing steps of the area: `payroll.vacation_reserve` (31), `payroll.diia_city_check`
/// (28), `payroll.check` (60), and the act of the inventory of the vacation reserve.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.closing_step(payroll_vacation_reserve::VacationReserveStep)
        .closing_step(diia_city_check::DiiaCityCheck)
        .closing_step(payroll_check::PayrollCheck)
        // The act of the reserve inventory on 31.12 is a form of the core document `month_closing`.
        .print_form(print::reserve_inventory_act::ReserveInventoryAct);
    // Its sample: December of the demo year closed again with the reserve.
    m.contribute::<samples::Samples>(samples::sample(
        &[document::MONTH_CLOSING],
        print::sample::build,
    ));
}
