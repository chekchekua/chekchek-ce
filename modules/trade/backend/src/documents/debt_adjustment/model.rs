//! The data structure of «Коригування боргу»: the header [`DebtAdjustmentHeader`] and its totals.

use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{CUSTOMER_SIDE, SUPPLIER_SIDE, Side};
use module_sdk_ledger::typed::{DocFields, DocTotals, FieldEnum, Ref};

use crate::documents::fields;

module_sdk_ledger::document_kind!(
    /// «Коригування боргу».
    pub DebtAdjustment = "trade.debt_adjustment"
);
module_sdk_ledger::typed_document!(DebtAdjustment => header = DebtAdjustmentHeader, totals = DebtAdjustmentTotals);

/// What moves between the two contracts.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AdjustedBalance {
    /// The debt: of the buyer (361) or ours to the supplier (631).
    #[value(code = "DEBT", label = "Борг")]
    Debt,
    /// The advance: of the buyer (681) or ours to the supplier (371).
    #[value(code = "ADVANCE", label = "Аванс")]
    Advance,
}

/// The header of «Коригування боргу»: the balance passes from `contract` to `new_contract`, two
/// contracts of one counterparty.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct DebtAdjustmentHeader {
    #[field(
        label = "Сторона",
        default_value(json!(Side::Customer.code())),
        hint = "Покупець — рахунки 361 і 681; постачальник — рахунки 631 і 371"
    )]
    pub side: Side,
    #[field(
        label = "Що переносимо",
        default_value(json!(AdjustedBalance::Debt.code())),
        hint = "Борг чи аванс за договором, з якого переносимо"
    )]
    pub balance_kind: AdjustedBalance,
    #[field(label = "Контрагент", party(settles))]
    pub counterparty: Ref<Counterparty>,
    #[field(
        label = "Договір",
        ctor = fields::party_contract(
            Self::F.counterparty.name(),
            Self::F.side.name(),
            &[
                (Side::Customer.code(), CUSTOMER_SIDE),
                (Side::Supplier.code(), SUPPLIER_SIDE),
            ]
        ),
        hint = "Договір, за яким тепер обліковано борг чи аванс"
    )]
    pub contract: Ref<Contract>,
    #[field(
        label = "На договір",
        ctor = fields::party_contract(
            Self::F.counterparty.name(),
            Self::F.side.name(),
            &[
                (Side::Customer.code(), CUSTOMER_SIDE),
                (Side::Supplier.code(), SUPPLIER_SIDE),
            ]
        ),
        hint = "Інший договір того самого контрагента"
    )]
    pub target_contract: Ref<Contract>,
    #[field(label = "Сума", hint = "Сума, що переходить на інший договір")]
    pub amount: Amount,
    #[field(
        label = "Підстава",
        hint = "Додаткова угода, лист контрагента чи акт звірки: номер і дата"
    )]
    pub basis: Option<String>,
    /// The due date of the debt moved: the limitation period and the aging run on from it. The
    /// parties move the debt, they do not postpone it.
    #[field(
        label = "Оплатити до",
        hint = "Найраніший строк оплати боргу за попереднім договором: прострочення й позовна давність рахуються від нього. Змініть, лише якщо угода встановила новий строк",
        visible_when(Condition::field_in(Self::F.balance_kind, &["DEBT"])),
        derived(super::DUE_DATE_RULE, &["side", "balanceKind", "contract"])
    )]
    pub due_date: Option<Date>,
}

/// The totals: the amount moved.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct DebtAdjustmentTotals {
    #[field(no_meta, default)]
    pub total: Amount,
}
