//! What the area «Зарплата» adds to the objects it does not own: one file per target.
//!
//! * [`item`]: «Дія Сіті: вид діяльності» of the core items (the subject of a sale), its reason and
//!   warning for a database with a resident;
//! * [`income_item`]: the same field of the core income items (a royalty on 719);
//! * [`output_rates`]: the piece rates of the employee for kilometres, trips and revenue;
//! * [`person`]: the tax residence of a natural person by dates;
//! * [`salary_project`]: the contract of the salary project and the file template of its register
//!   on a bank account card.

pub mod income_item;
pub mod item;
pub mod output_rates;
pub mod person;
pub mod salary_project;

use module_sdk_ledger::ModuleBuilder;

/// Registers the extensions (in the place of the old registration functions: the item, then the
/// income item), then the salary project of a bank account and the tables of the cards of people.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.extend::<crate::payroll::queries::diia::qualified::DiiaActivityOfItem>()
        .extend::<crate::payroll::queries::diia::qualified::DiiaActivityOfIncomeItem>()
        .extend::<salary_project::SalaryProjectOnBankAccount>()
        .extend::<person::TaxStatusOnPerson>()
        .extend::<output_rates::OutputRatesOnEmployee>();
    output_rates::register(m);
}
