//! Register `production.overhead` «Розподіл загальновиробничих витрат».

use module_sdk_ledger::kinds::{Division, ExpenseItem, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::attrs::Attr;
use module_sdk_ledger::typed::{Ref, RegisterRecord};
use serde::{Deserialize, Serialize};

use crate::model::articles::Behavior;

/// Overhead allocation of the month by items of 91 (written by the level steps).
pub const OVERHEAD_CALC: &str = OverheadRecord::CODE;

/// A record of `production.overhead`: a division's item of 91 with its behaviour (НП(С)БО 16 п. 16:
/// variable and fixed overheads). It holds either the item's amount with its allocated and
/// unallocated parts, or the part allocated to a product with that product's base.
#[derive(RegisterRecord, Debug, Clone, PartialEq, Default)]
#[register(
    code = "production.overhead",
    label = "Розподіл загальновиробничих витрат",
    turnover
)]
pub struct OverheadRecord {
    #[dim(label = "Підрозділ")]
    pub division: Option<Ref<Division>>,
    #[dim(label = "Стаття ЗВВ")]
    pub article: Option<Ref<ExpenseItem>>,
    #[dim(label = "Поведінка")]
    pub behavior: Option<Behavior>,
    #[dim(label = "Продукт")]
    pub product: Option<Ref<Item>>,
    #[resource(label = "Сума ЗВВ")]
    pub amount: Amount,
    #[resource(label = "Розподілено")]
    pub allocated: Amount,
    #[resource(label = "Не розподілено (на собівартість реалізації)")]
    pub unallocated: Amount,
    #[resource(label = "База розподілу продукту")]
    pub base: Amount,
}

/// The attribute of the part allocated to a product of a workshop that the division serves: the
/// workshop, whose 23 has it. A product of the division itself has no such attribute.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(transparent)]
#[repr(transparent)]
pub struct ServedShop(pub Ref<Division>);

impl Attr for ServedShop {
    const KEY: &'static str = "workshop";
}

pub fn def() -> RegisterDef {
    OverheadRecord::register_def()
}
