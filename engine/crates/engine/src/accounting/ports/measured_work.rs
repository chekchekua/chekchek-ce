//! The port of the measures of work that the documents of other modules keep: the kilometres and the
//! trips of the waybills of a driver, the revenue of the shops.
//!
//! КЗпП ст. 97 ч. 1–2: labour is paid by the piece too, at the rates the enterprise sets. The payroll
//! multiplies a measure by the rate of the employee's card, so nobody copies the numbers into an
//! order. The arity is `Many`: the module of the vehicles answers for the waybills, the retail
//! module for the Z-reports. Without a provider there is nothing measured.

use kernel::trace::DocRef;
use kernel::{Date, Exact};

use crate::error::Result;
use crate::kinds::{Employee, Organization, Warehouse};
use crate::posting::BoundedReads;
use crate::typed::{FieldEnum, Ref};

/// What a document measures: a closed list, because the rate of each has its own unit.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum WorkMeasure {
    #[value(code = "MILEAGE", label = "Пробіг за подорожніми листами, км")]
    Mileage,
    #[value(code = "TRIPS", label = "Рейси за подорожніми листами")]
    Trips,
    #[value(code = "REVENUE", label = "Виручка магазину з ПДВ")]
    Revenue,
    #[value(code = "REVENUE_NET", label = "Виручка магазину без ПДВ й акцизу")]
    RevenueNet,
}

impl WorkMeasure {
    /// A sum of money: the pay is a percent of it. The others are paid by a rate per unit.
    pub fn is_revenue(self) -> bool {
        match self {
            WorkMeasure::Revenue | WorkMeasure::RevenueNet => true,
            WorkMeasure::Mileage | WorkMeasure::Trips => false,
        }
    }
}

/// Whose work a measure is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkOf {
    /// The employee the document names: the driver of a waybill.
    Employee(Ref<Employee>),
    /// The shop on this warehouse: those who worked there that day.
    Shop(Ref<Warehouse>),
}

/// A measure of the work by one posted document.
#[derive(Debug, Clone, PartialEq)]
pub struct MeasuredWork {
    pub document: DocRef,
    pub of: WorkOf,
    pub measure: WorkMeasure,
    /// Kilometres, trips or hryvnias; negative when the shop returned more than it sold.
    pub quantity: Exact,
    /// The document does not state the quantity, and the module took the least it proves: one trip
    /// of a waybill. The payroll says so.
    pub is_assumed: bool,
}

/// The measures of work of the documents of a module.
#[engine_macros::scoped]
pub trait MeasuredWorks: Send + Sync {
    /// The measures of the posted documents of `org` dated `from..=to`, by date.
    fn works(
        &self,
        ctx: &dyn BoundedReads,
        org: Ref<Organization>,
        from: Date,
        to: Date,
    ) -> Result<Vec<MeasuredWork>>;
}

/// The rates that pay for a measure of work. The payroll provides it: a document of another module
/// asks whether a measure is paid before it lets the accountant leave the quantity blank.
#[engine_macros::scoped]
pub trait PaidMeasures: Send + Sync {
    /// Whether a rate above zero pays `employee` for `measure` on the date `on`.
    fn is_paid(
        &self,
        ctx: &dyn BoundedReads,
        employee: Ref<Employee>,
        measure: WorkMeasure,
        on: Date,
    ) -> Result<bool>;
}
