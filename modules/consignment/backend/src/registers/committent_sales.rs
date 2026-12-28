//! Register `consignment.committent_sales` «Продані товари комітентів без звіту»: the goods of a
//! committent that we, the commission agent, have sold and not yet reported (ЦКУ ст. 1022 ч. 1).
//! «Продаж товарів комітента» adds the goods, «Звіт комітентові» takes them out. The balance is
//! always controlled: a sale is reported once.
//!
//! The unsold goods are not here: they are on the off-balance account 024
//! (`crate::documents::held_stock`).

use module_sdk_ledger::kinds::{Contract, Counterparty, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, RegisterRecord};

/// Code of the register.
pub const COMMITTENT_SALES: &str = CommittentSalesRecord::CODE;

/// A record of `consignment.committent_sales`: goods sold (+) or reported to the committent (−).
#[derive(RegisterRecord, Debug, Clone, PartialEq)]
#[register(
    code = "consignment.committent_sales",
    label = "Продані товари комітентів без звіту",
    balance,
    control_negative(
        &[
            CommittentSalesRecord::F.counterparty.name(),
            CommittentSalesRecord::F.contract.name(),
            CommittentSalesRecord::F.item.name(),
        ],
        &[CommittentSalesRecord::F.qty.name()]
    )
)]
pub struct CommittentSalesRecord {
    #[dim(label = "Комітент")]
    pub counterparty: Option<Ref<Counterparty>>,
    #[dim(label = "Договір")]
    pub contract: Option<Ref<Contract>>,
    #[dim(label = "Номенклатура")]
    pub item: Option<Ref<Item>>,
    #[resource(label = "Кількість")]
    pub qty: Qty,
    /// The price paid by the buyers, with VAT.
    #[resource(label = "Сума з ПДВ")]
    pub amount: Amount,
    /// The VAT of the sale that a committent who is not a VAT payer bears: the proceeds are owed to
    /// it without this tax (п. 189.4 ПКУ). Zero for a committent who is a payer.
    #[resource(label = "ПДВ, що зменшує суму комітента")]
    pub withheld_vat: Amount,
}

/// Identifiers of the register's dimensions and resources.
pub const F: CommittentSalesRecordFields = CommittentSalesRecord::F;

/// The definition of the register (generated from [`CommittentSalesRecord`]).
pub fn def() -> RegisterDef {
    CommittentSalesRecord::register_def()
}
