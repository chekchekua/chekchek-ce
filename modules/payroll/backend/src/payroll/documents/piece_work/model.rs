//! «Наряд на відрядну роботу» as a structure: the works with their piece rates ([`WorkLine`]) and
//! the workers who share the earnings ([`WorkerLine`]).

use module_sdk_ledger::kernel::{Hours, Price, Qty};
use module_sdk_ledger::kinds::{Employee, Item};
use module_sdk_ledger::links::Executes;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocFields, DocTables, DocTotals, Link, Ref, TableId};

use super::PieceWorkOrder;
use super::participation::Participation;
use crate::hr::{BusinessTrip, TRIP_OF, by_field};

module_sdk_ledger::typed_document!(
    PieceWorkOrder => header = PieceWorkHeader, tables = PieceWorkTables, totals = PieceWorkTotals
);

/// The header: the basis of the rates.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct PieceWorkHeader {
    #[field(
        label = "Підстава",
        hint = "Документ, яким підприємство встановило розцінки: колективний договір, положення про оплату праці, наказ (ст. 97 КЗпП)"
    )]
    pub basis: Option<String>,
}

/// A row of «Роботи»: what was made and accepted, at the piece rate.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct WorkLine {
    #[field(label = "Робота (операція)")]
    pub work: String,
    #[field(
        label = "Виріб",
        hint = "Виріб, для якого виконано роботу: на його собівартість зарплату за нарядом відносить закриття місяця"
    )]
    pub product: Option<Ref<Item>>,
    #[field(label = "Кількість", hint = "Прийнята кількість виробів або операцій")]
    pub qty: Qty,
    #[field(label = "Розцінка")]
    pub piece_rate: Price,
    #[field(label = "Сума", read_only, default)]
    pub amount: Amount,
}

/// A row of «Виконавці»: a worker and his part of the earnings of the order.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct WorkerLine {
    #[field(
        label = "Працівник",
        party(role = EMPLOYEE),
        choice(module_sdk_ledger::people::EMPLOYED_ON
            .by_context(ChoiceContextKey::Date)
            .message("Працівник «{value}» не працює в організації на дату наряду"))
    )]
    pub employee: Ref<Employee>,
    #[field(
        label = "КТУ",
        default_value(json!("1")),
        hint = "Коефіцієнт трудової участі: частка в заробітку бригади — КТУ × години. Для одного виконавця не впливає"
    )]
    pub participation: Option<Participation>,
    #[field(
        label = "Години",
        hint = "Години роботи за нарядом. У бригаді заповніть для всіх або не заповнюйте нікому — тоді заробіток ділиться лише за КТУ"
    )]
    pub hours: Option<Hours>,
    /// The business trip the work was done on ([`super::trip`]).
    #[field(
        label = "Відрядження",
        hint = "Якщо роботу виконано у відрядженні: за його дні належить більша з двох сум — за нарядами чи середній заробіток (ч. 5 ст. 121 КЗпП)",
        choice(ChoiceParam::status_in(&[DocStatus::Posted]).message("{value} не проведено")),
        choice(
            by_field(&TRIP_OF, Self::F.employee.name())
                .message("«{value}» — наказ не цього працівника або без днів у місяці наряду")
        )
    )]
    pub trip: Option<Link<Executes, BusinessTrip>>,
    #[field(label = "Сума", read_only, default)]
    pub amount: Amount,
}

/// The table parts of the order.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct PieceWorkTables {
    #[table(label = "Роботи")]
    pub piece_works: Vec<WorkLine>,
    #[table(label = "Виконавці")]
    pub workers: Vec<WorkerLine>,
}

/// The totals: the earnings of the order.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct PieceWorkTotals {
    #[field(no_meta, default)]
    pub total: Amount,
}

/// The works of the order.
pub const WORKS: TableId<WorkLine, PieceWorkTables> = PieceWorkTables::F.piece_works;
/// The workers of the order.
pub const WORKERS: TableId<WorkerLine, PieceWorkTables> = PieceWorkTables::F.workers;
