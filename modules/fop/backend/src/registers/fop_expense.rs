//! Turnover register `fop.expense` «Витрати платника податку (облік доходів і витрат)»: paid
//! expenses, written by the calculator `fop.income` from the register `money_nature`; the
//! depreciation of a leased object — by the closing step `fop.lease_depreciation`.

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::kinds::{Counterparty, Employee, Tax};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::attrs::Attr;
use module_sdk_ledger::typed::{FieldEnum, Ref, RegisterRecord};

use crate::model::visibility::for_fop;

/// Turnover register «Витрати (облік доходів і витрат)»: paid expenses for VAT payers of the 3rd
/// group (п. 296.1 абз. 2 ПКУ, наказ Мінфіну № 405) and entrepreneurs on the general system
/// (п. 177.4 ПКУ). A record of a tax payment keeps the tax (`tax`), because the form № 405 puts the
/// withheld ПДФО and military levy into the employees' pay and ЄСВ into its own column.
pub const EXPENSE: &str = ExpenseRecord::CODE;

/// Expense kinds of `fop.expense`.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExpenseKind {
    #[value(code = "GOODS", label = "Оплата постачальникам")]
    Goods,
    /// Графа 6 of the form of Порядок № 261: the goods paid for and sold or used (the calculator
    /// `fop.goods_expense`): no payment of the day.
    #[value(
        code = "GOODS_SOLD",
        label = "Вартість проданих і використаних товарів"
    )]
    GoodsSold,
    /// The goods in the expenses of the closed months of the year that are not sold: the
    /// correction of a former release (the closing step `fop.lease_depreciation`).
    #[value(
        code = "GOODS_CORRECTION",
        label = "Виправлення: оплачений, але не проданий товар"
    )]
    GoodsCorrection,
    #[value(code = "SALARY", label = "Заробітна плата")]
    Salary,
    #[value(code = "TAXES", label = "Податки і внески за працівників")]
    Taxes,
    #[value(code = "FEES", label = "Банківські послуги")]
    Fees,
    /// The depreciation of an object under a finance lease, by the choice of the entrepreneur
    /// (пп. 177.4.6 ПКУ; the closing step `fop.lease_depreciation`): no payment.
    #[value(code = "DEPRECIATION", label = "Амортизація")]
    Depreciation,
    #[value(code = "OTHER", label = "Інші витрати")]
    Other,
}

/// A paid expense.
#[derive(RegisterRecord, Debug, Clone, PartialEq)]
#[register(
    code = "fop.expense",
    label = "Витрати платника податку (облік доходів і витрат)",
    turnover
)]
pub struct ExpenseRecord {
    #[dim(label = "Вид витрат")]
    pub kind: ExpenseKind,
    #[dim(label = "Контрагент")]
    pub counterparty: Option<Ref<Counterparty>>,
    /// The employee paid (wages): the payee of the book that is no counterparty.
    #[dim(label = "Працівник")]
    pub employee: Option<Ref<Employee>>,
    #[dim(label = "Податок")]
    pub tax: Option<Ref<Tax>>,
    #[resource(label = "Сума без ПДВ, грн")]
    pub amount: Amount,
    #[resource(label = "Сплачено, грн")]
    pub gross: Amount,
    #[resource(label = "ПДВ, грн")]
    pub vat: Amount,
    /// The object of the depreciation: «облік вартості, яка амортизується, ведеться за кожним
    /// об'єктом» (пп. 177.4.8 ПКУ).
    #[attr(rename = "asset")]
    pub asset: Option<Ref<FixedAsset>>,
}

/// A record of the closing about the months before its own: what a release before this one counted
/// wrongly in them. It is an expense of the year, but not of the month it stands in: the base of
/// ЄСВ за себе is the income of its own month (п. 2 ч. 1 ст. 7 Закону № 2464-VI).
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OfClosedMonths {
    /// The first day of the month that corrects them.
    pub corrected_in: Date,
}

impl Attr for OfClosedMonths {
    const KEY: &'static str = "ofClosedMonths";
}

pub fn def() -> RegisterDef {
    ExpenseRecord::register_def()
        // A legal entity on the single tax keeps no record of expenses for the tax.
        .applies(for_fop())
}
