//! Register `retail.excise` «Акцизний податок з роздрібного продажу», a turnover register: the events
//! of the retail excise by the place of trade (the shop's warehouse), the group of goods (a row of
//! додаток 5 to the excise return) and the item. A return is an expense movement (sign −1). It is
//! the source of the return and is written with the entries Дт 70x / 949 Кт 641 of the excise.

use module_sdk_ledger::kinds::{Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, RegisterRecord};

use crate::model::excise::ExciseGroup;

/// Code of the register of the retail excise.
pub const RETAIL_EXCISE: &str = RetailExciseRecord::CODE;

/// A record of `retail.excise`: goods sold (+), returned (−) or counted as sold (пп. 14.1.212 ПКУ).
#[derive(RegisterRecord, Debug, Clone, PartialEq)]
#[register(
    code = "retail.excise",
    label = "Акцизний податок з роздрібного продажу",
    turnover
)]
pub struct RetailExciseRecord {
    #[dim(label = "Склад магазину")]
    pub warehouse: Option<Ref<Warehouse>>,
    #[dim(label = "Група")]
    pub group: Option<ExciseGroup>,
    #[dim(label = "Номенклатура")]
    pub item: Option<Ref<Item>>,
    /// The base of пп. 214.1.4 ПКУ: with VAT, without this excise.
    #[resource(label = "База оподаткування")]
    pub base: Amount,
    #[resource(label = "Акцизний податок")]
    pub excise: Amount,
}

/// The definition of the register (generated from [`RetailExciseRecord`]).
pub fn def() -> RegisterDef {
    RetailExciseRecord::register_def()
}
