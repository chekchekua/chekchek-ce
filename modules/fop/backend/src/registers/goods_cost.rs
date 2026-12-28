//! Turnover register `fop.goods_cost` «Оплачена й використана вартість товарів»: what an
//! entrepreneur on the general system paid the suppliers for goods and what of them is sold (with
//! the buyer's money received) or used. Written by the calculator of the same code; the calculator
//! `fop.goods_expense` books the smaller of the two in `fop.expense`.

use module_sdk_ledger::kinds::{Contract, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::attrs::Attr;
use module_sdk_ledger::typed::{AnyDocRef, FieldEnum, Ref, RegisterRecord};

use crate::model::visibility::for_fop;

/// What happened to the goods.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GoodsCostKind {
    #[value(code = "PAID", label = "Оплачено постачальникові")]
    Paid,
    #[value(code = "USED", label = "Продано чи використано")]
    Used,
    /// The supplier lowered the price of goods already sold or used: negative.
    #[value(code = "CHEAPER", label = "Знижка на продане чи використане")]
    Cheaper,
    /// The method of valuing the issues changed to the average cost: the payment for the goods left
    /// in the stock goes from their receipt (negative) to the item.
    #[value(
        code = "MOVED",
        label = "Оплату залишку перенесено з надходження на номенклатуру"
    )]
    Moved,
}

/// The cost of goods paid for or used.
#[derive(RegisterRecord, Debug, Clone, PartialEq)]
#[register(
    code = "fop.goods_cost",
    label = "Оплачена й використана вартість товарів (ФОП на загальній системі)",
    turnover
)]
pub struct GoodsCostRecord {
    /// The receipt the goods came by (the batch of the stock); none at the average cost.
    #[dim(label = "Надходження")]
    pub batch: Option<AnyDocRef>,
    #[dim(label = "Номенклатура")]
    pub item: Ref<Item>,
    #[dim(label = "Що сталося")]
    pub kind: GoodsCostKind,
    /// The contract whose settlements gave the row; none for a use without a debt of a buyer and
    /// for the opening balances.
    #[dim(label = "Договір")]
    pub contract: Option<Ref<Contract>>,
    #[resource(label = "Вартість, грн")]
    pub amount: Amount,
}

/// The payment to the supplier that a row comes from.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CostOrigin {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paid_on: Option<Date>,
    /// The document of the payment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paid_by: Option<Id>,
}

impl Attr for CostOrigin {
    const KEY: &'static str = "costOrigin";
}

pub fn def() -> RegisterDef {
    GoodsCostRecord::register_def()
        // A legal entity on the single tax keeps no record of expenses for the tax.
        .applies(for_fop())
}
