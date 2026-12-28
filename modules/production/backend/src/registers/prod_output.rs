//! Register `production.output` «Випуск продукції».

use module_sdk_ledger::analytics::object::AnalyticObject;
use module_sdk_ledger::kinds::{Division, Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::attrs::Attr;
use module_sdk_ledger::typed::{FieldEnum, Ref, RegisterRecord};
use serde::{Deserialize, Serialize};

use super::prod_issues::ORDER_DIM;
use crate::documents::production_order::ProductionOrder;

/// Output of the month: products and semis to stock, services, by-products.
pub const OUTPUT: &str = OutputRecord::CODE;

/// The kind of an output (`prod_output.kind`). НП(С)БО 16 п. 11: the costs of by-products are
/// measured at their possible sale price less the costs of the sale.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ReleaseKind {
    #[value(code = "PRODUCT", label = "Продукція")]
    Product,
    #[value(code = "SEMI", label = "Напівфабрикати")]
    Semi,
    #[value(code = "SERVICE", label = "Роботи, послуги")]
    Service,
    #[value(code = "BYPRODUCT", label = "Супутня продукція")]
    ByProduct,
}

impl ReleaseKind {
    /// Products and semis go to stock (the batches the closing corrects).
    pub fn is_stock(self) -> bool {
        match self {
            ReleaseKind::Product | ReleaseKind::Semi => true,
            ReleaseKind::Service | ReleaseKind::ByProduct => false,
        }
    }
}

/// A record of `production.output`: an output of a product of a division to a warehouse (and its
/// order), in quantity and at the planned cost.
#[derive(RegisterRecord, Debug, Clone, PartialEq)]
#[register(code = "production.output", label = "Випуск продукції", turnover)]
pub struct OutputRecord {
    #[dim(label = "Підрозділ")]
    pub division: Option<Ref<Division>>,
    #[dim(label = "Продукт")]
    pub item: Option<Ref<Item>>,
    #[dim(label = "Склад")]
    pub warehouse: Option<Ref<Warehouse>>,
    #[dim(label = "Виробниче замовлення", ctor = new(ORDER_DIM))]
    pub order: Option<Ref<ProductionOrder>>,
    #[dim(label = "Вид випуску")]
    pub kind: Option<ReleaseKind>,
    #[resource(label = "Кількість")]
    pub qty: Qty,
    #[resource(label = "Сума за плановою собівартістю")]
    pub planned_amount: Amount,
}

/// The attribute of a work or a service handed over: the cost object whose costs it closes (a
/// contract, an order). An output to stock has none.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(transparent)]
#[repr(transparent)]
pub struct DeliveredObject(pub Ref<AnalyticObject>);

impl Attr for DeliveredObject {
    const KEY: &'static str = "costObject";
}

pub fn def() -> RegisterDef {
    OutputRecord::register_def()
}
