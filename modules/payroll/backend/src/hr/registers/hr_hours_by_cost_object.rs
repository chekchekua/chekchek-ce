//! Register `hr.hours_by_cost_object` (turnovers): the hours of the employees by cost object or
//! direction from the posted «Облік часу за об'єктами витрат», one movement per row, on its day (a
//! row without a day: on the last day of the month). The values derived from the cost object are
//! not kept here: an entry takes them on its own date.

use module_sdk_ledger::analytics::object::AnalyticObject;
use module_sdk_ledger::kinds::Employee;
use module_sdk_ledger::ports::LaborDirection;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, RegisterRecord};

pub const HOURS_BY_COST_OBJECT: &str = "hr.hours_by_cost_object";

/// Turnover register `hr.hours_by_cost_object`: hours by employee and by cost object or direction
/// (both blank: the hours without an object).
#[derive(RegisterRecord, Debug, Clone, PartialEq)]
#[register(
    code = HOURS_BY_COST_OBJECT,
    label = "Кадри: години за об'єктами витрат",
    turnover
)]
pub struct CostObjectHoursMove {
    #[dim(label = "Працівник")]
    pub employee: Ref<Employee>,
    #[dim(label = "Об'єкт витрат")]
    pub cost_object: Option<Ref<AnalyticObject>>,
    #[dim(label = "Напрям")]
    pub direction: Option<LaborDirection>,
    #[resource(label = "Годин")]
    pub hours: Qty,
}

/// The definition of the register ([`CostObjectHoursMove`]).
pub fn def() -> RegisterDef {
    CostObjectHoursMove::register_def()
}
