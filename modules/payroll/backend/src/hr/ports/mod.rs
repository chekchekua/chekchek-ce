//! The ports this area provides: the personnel records (`module_sdk_ledger::ports::Staffing`: the
//! hire and dismissal orders, the long absences, the headcount of a month) and the months of the
//! wages paid on a date (`module_sdk_ledger::ports::WagePayments`: the period in the purpose of a
//! tax payment) and the hours of the employees by cost object
//! (`module_sdk_ledger::ports::LaborHours`) and the part of the wages on 23 that is not the basic wage
//! (`module_sdk_ledger::ports::WageStructure`). So the single tax (the employee limits) and the financial statements (the category
//! of an enterprise) count employees without depending on this crate or naming its registers,
//! documents and methods.

mod labor_hours;
mod staffing;
mod wage_payments;
mod wage_structure;

use module_sdk_ledger::ModuleBuilder;

pub use labor_hours::LaborHoursPort;
pub use staffing::StaffingPort;
pub use wage_payments::WagePaymentsPort;
pub use wage_structure::WageStructurePort;

/// Provides the ports of the area.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn module_sdk_ledger::ports::Staffing>(StaffingPort)
        // The months of the wages paid on a date: the period of the taxes paid with them.
        .contribute::<dyn module_sdk_ledger::ports::WagePayments>(WagePaymentsPort)
        // The hours by cost object and by the timesheet: the closing allocates the labour costs.
        .contribute::<dyn module_sdk_ledger::ports::LaborHours>(LaborHoursPort)
        // The wages on 23 that are not the basic wage: the base of the overhead of production.
        .contribute::<dyn module_sdk_ledger::ports::WageStructure>(WageStructurePort);
}
