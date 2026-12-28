//! Register `inventory.low_value_in_use` «МШП в експлуатації», a balance register: how many
//! low-value items each responsible person has in use and where.
//!
//! НП(С)БО 9 п. 23: the value of low-value items leaves the balance sheet when they are put into
//! use, «з подальшою організацією оперативного кількісного обліку таких предметів за місцями
//! експлуатації і відповідними особами протягом строку їх фактичного використання». So the register
//! keeps quantities only and has no mirror in the ledger: no account holds these items. The
//! documents «Передача МШП в експлуатацію», «Переміщення МШП в експлуатації» and «Списання МШП з
//! експлуатації» move it.
//!
//! **Negative balance control**: a person hands on or writes off no more than they received, so the
//! quantity by person, place and item never goes below zero (1003).

use module_sdk_ledger::kinds::{Division, Employee, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, RegisterRecord};

/// A record of `inventory.low_value_in_use`.
#[derive(RegisterRecord, Debug, Clone, PartialEq)]
#[register(
    code = "inventory.low_value_in_use",
    label = "МШП в експлуатації",
    balance,
    control_negative(
        &[
            LowValueRecord::F.responsible.name(),
            LowValueRecord::F.division.name(),
            LowValueRecord::F.item.name(),
        ],
        &[LowValueRecord::F.qty.name()]
    )
)]
pub struct LowValueRecord {
    #[dim(label = "Відповідальна особа")]
    pub responsible: Option<Ref<Employee>>,
    #[dim(label = "Місце експлуатації")]
    pub division: Option<Ref<Division>>,
    #[dim(label = "Номенклатура")]
    pub item: Option<Ref<Item>>,
    #[resource(label = "Кількість")]
    pub qty: Qty,
}
