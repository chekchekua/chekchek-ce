//! The data structure of «Списання кредиторської заборгованості»: the header
//! [`PayableWriteOffHeader`], the debts [`PayableRow`], the commission and the totals.

use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{CUSTOMER_SIDE, SUPPLIER_SIDE, Side};
use module_sdk_ledger::typed::{DocFields, DocTables, DocTotals, FieldEnum, Ref};

use crate::documents::fields;

module_sdk_ledger::document_kind!(
    /// «Списання кредиторської заборгованості».
    pub PayableWriteOff = "trade.payable_write_off"
);
module_sdk_ledger::typed_document!(PayableWriteOff => header = PayableWriteOffHeader, tables = PayableWriteOffTables, totals = PayableWriteOffTotals);

/// What we owe.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DebtKind {
    /// For what we received: 631 / 632.
    #[value(code = "PAYABLE", label = "Борг постачальнику (631)")]
    Payable,
    /// A supply for the money a buyer paid in advance: 681.
    #[value(code = "ADVANCE", label = "Одержаний аванс (681)")]
    Advance,
}

impl DebtKind {
    /// The side of the settlements of the debt.
    pub(crate) fn side(self) -> Side {
        match self {
            DebtKind::Payable => Side::Supplier,
            DebtKind::Advance => Side::Customer,
        }
    }
}

/// Where a debt arose, which gives the account of its income (Інструкція № 291, субрахунки 717 і
/// 746).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DebtOrigin {
    /// In the operating cycle: Кт 717.
    #[value(code = "OPERATING", label = "Операційний цикл (дохід 717)")]
    Operating,
    /// Outside it (non-current assets, financial operations): Кт 746.
    #[value(code = "OTHER", label = "Не операційний цикл (дохід 746)")]
    Other,
}

/// The header: the basis of the write-off.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct PayableWriteOffHeader {
    #[field(
        label = "Акт інвентаризації",
        hint = "Акт інвентаризації кредиторської заборгованості, строк позовної давності якої минув: номер і дата (Положення про інвентаризацію № 879, розд. III п. 7.5)"
    )]
    pub inventory_act: Option<String>,
    #[field(
        label = "Наказ",
        hint = "Наказ про списання заборгованості: номер і дата"
    )]
    pub order: Option<String>,
}

/// A row: our debt under a contract and what is written off.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct PayableRow {
    #[field(
        label = "Вид",
        default_value(json!(DebtKind::Payable.code())),
        hint = "Борг постачальнику — за одержане. Одержаний аванс — гроші покупця, під які ви нічого не поставили"
    )]
    pub kind: DebtKind,
    #[field(label = "Кредитор", party(settles))]
    pub counterparty: Ref<Counterparty>,
    #[field(
        label = "Договір",
        ctor = fields::party_contract(
            Self::F.counterparty.name(),
            Self::F.kind.name(),
            &[
                (DebtKind::Payable.code(), SUPPLIER_SIDE),
                (DebtKind::Advance.code(), CUSTOMER_SIDE),
            ]
        ),
        hint = "Договір, за яким ми винні"
    )]
    pub contract: Ref<Contract>,
    #[field(
        label = "Заборгованість на дату списання",
        read_only,
        hint = "Наш борг за договором (рахунок 631, 632 або 681) перед цим документом"
    )]
    pub debt_balance: Option<Amount>,
    #[field(label = "Сума", hint = "Сума боргу, яку списують")]
    pub amount: Amount,
    #[field(
        label = "Походження боргу",
        default_value(json!(DebtOrigin::Operating.code())),
        hint = "Борг за товари, роботи, послуги — операційний цикл. Борг за необоротні активи чи фінансові операції — ні"
    )]
    pub debt_origin: DebtOrigin,
    /// The term of the supply an advance was paid for, since which the limitation period runs (ЦКУ
    /// ст. 261 ч. 5). Blank: the day of the money (a supply with no term is due on demand, ст. 530
    /// ч. 2, so the earliest day the period could begin on).
    #[field(
        label = "Строк виконання",
        hint = "Для одержаного авансу: день, до якого ви мали поставити товар чи виконати роботу, — від нього минають три роки позовної давності. Порожньо — день одержання авансу",
        visible_when(Condition::field_in(Self::F.kind, &["ADVANCE"]))
    )]
    pub due_date: Option<Date>,
    #[field(
        label = "Документ-підтвердження",
        hint = "Накладна, акт чи договір, за якими виник борг: номери й дати"
    )]
    pub evidence: Option<String>,
}

/// The table parts: the debts and the commission that signs the act.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct PayableWriteOffTables {
    #[table(label = "Кредитори")]
    pub payables: Vec<PayableRow>,
    #[table(label = module_sdk_ledger::people::COMMISSION_LABEL)]
    pub commission: Vec<module_sdk_ledger::people::CommissionMember>,
}

/// The totals: what is written off.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct PayableWriteOffTotals {
    #[field(no_meta, default)]
    pub total: Amount,
}
