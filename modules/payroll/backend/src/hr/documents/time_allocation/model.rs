//! «Облік часу за об'єктами витрат» as types: the header [`TimeAllocationHeader`] (the month), the
//! rows [`TimeAllocationRow`] (an employee, a cost object or a direction, the hours) and the totals
//! [`TimeAllocationTotals`].

use chrono::NaiveDate;
use module_sdk_ledger::analytics::Analytics;
use module_sdk_ledger::analytics::object::AnalyticObject;
use module_sdk_ledger::kernel::Hours;
use module_sdk_ledger::kinds::{Division, Employee};
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::ports::{LaborDirection, LaborTarget};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocFields, DocTables, DocTotals, Ref};

use super::TimeAllocation;

module_sdk_ledger::typed_document!(
    TimeAllocation => header = TimeAllocationHeader,
    tables = TimeAllocationTables,
    totals = TimeAllocationTotals
);

/// The header of «Облік часу за об'єктами витрат».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct TimeAllocationHeader {
    #[field(
        key,
        label = "Місяць",
        hint = "Береться з дати документа, доки його не змінено вручну",
        derived(crate::documents::follow::MONTH_OF_DATE_RULE, &["date"])
    )]
    pub period: Period,
    #[field(
        label = "Підрозділ",
        hint = "«Заповнити» візьме лише працівників підрозділу; порожньо — усіх"
    )]
    pub division: Option<Ref<Division>>,
}

/// A row of «Години»: what an employee spent a number of hours on.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct TimeAllocationRow {
    #[field(
        label = "Працівник",
        party(role = EMPLOYEE),
        choice(crate::hr::model::choice::worked_in_month())
    )]
    pub employee: Ref<Employee>,
    #[field(
        label = "Об'єкт витрат",
        hint = "Проєкт, замовлення чи договір, на який працював працівник. Порожньо — вкажіть напрям або лишіть години без об'єкта"
    )]
    pub cost_object: Option<Ref<AnalyticObject>>,
    #[field(
        label = "Напрям",
        hint = "Час не на об'єкт витрат: простій, навчання, дослідження й розробки"
    )]
    pub direction: Option<LaborDirection>,
    #[field(
        label = "День",
        hint = "Необов'язково. Потрібен у місяці, коли розробка починає капіталізуватися: години до й після дати обліковуються окремо"
    )]
    pub work_date: Option<NaiveDate>,
    #[field(label = "Годин")]
    pub hours: Hours,
    #[field(label = "Зміст роботи", ctor = text)]
    pub work_content: Option<String>,
    /// The values of a row with a direction, for its expense account. A row with a cost object has
    /// none: they derive from the object, so the form shows them only with a direction (otherwise a
    /// row would have two columns for the same project).
    #[field(
        label = "Аналітика",
        meta = |f: FieldMeta| f.visible_when(Condition::field_not_in(Self::F.direction, &[""]))
    )]
    pub analytics: Option<Analytics>,
}

/// The table parts of «Облік часу за об'єктами витрат».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct TimeAllocationTables {
    #[table(label = "Години")]
    pub rows: Vec<TimeAllocationRow>,
}

/// The totals: all the hours and those without a cost object and a direction.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct TimeAllocationTotals {
    #[field(label = "Годин")]
    pub hours: Option<Hours>,
    #[field(label = "Без об'єкта витрат")]
    pub unallocated_hours: Option<Hours>,
}

/// What the hours of a row belong to. The checks of the document reject a row with both a cost
/// object and a direction.
pub fn target_of(
    cost_object: Option<Ref<AnalyticObject>>,
    direction: Option<LaborDirection>,
    analytics: Option<Analytics>,
) -> LaborTarget {
    match (cost_object, direction) {
        (Some(object), _) => LaborTarget::CostObject(object),
        (None, Some(direction)) => LaborTarget::Direction {
            direction,
            analytics: match analytics {
                Some(values) => values,
                None => Analytics::new(),
            },
        },
        (None, None) => LaborTarget::Unallocated,
    }
}
