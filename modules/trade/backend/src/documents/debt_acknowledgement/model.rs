//! The data structure of «Визнання боргу»: the header [`DebtAcknowledgementHeader`] and its totals.

use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{CUSTOMER_SIDE, SUPPLIER_SIDE, Side};
use module_sdk_ledger::typed::{DocFields, DocTotals, FieldEnum, Ref};

use crate::documents::fields;

module_sdk_ledger::document_kind!(
    /// «Визнання боргу».
    pub DebtAcknowledgement = "trade.debt_acknowledgement"
);
module_sdk_ledger::typed_document!(DebtAcknowledgement => header = DebtAcknowledgementHeader, totals = DebtAcknowledgementTotals);

/// The act of the debtor that shows it acknowledges the debt (ЦКУ ст. 264 ч. 1).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AcknowledgementKind {
    #[value(code = "RECONCILIATION_ACT", label = "Підписаний акт звірки")]
    ReconciliationAct,
    #[value(
        code = "LETTER",
        label = "Лист боржника (гарантійний, прохання про відстрочку)"
    )]
    Letter,
    #[value(code = "PARTIAL_PAYMENT", label = "Часткова сплата боргу")]
    PartialPayment,
    #[value(code = "OTHER", label = "Інша дія, що свідчить про визнання боргу")]
    Other,
}

/// Whether the acknowledgement is only recorded or its legal ground is confirmed: only the latter
/// interrupts the limitation period.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AcknowledgementState {
    /// The fact is recorded; the limitation period runs as before.
    #[value(code = "RECORDED", label = "Зафіксовано")]
    Recorded,
    /// The authority of the signatory, the content, the primary documents and the moment are
    /// checked: the period begins anew.
    #[value(code = "GROUNDS_CONFIRMED", label = "Визнання підтверджено")]
    Confirmed,
}

/// The header of «Визнання боргу».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct DebtAcknowledgementHeader {
    #[field(
        label = "Сторона",
        default_value(json!(Side::Customer.code())),
        hint = "Покупець — борг перед нами; постачальник — наш борг перед ним, який визнали ми"
    )]
    pub side: Side,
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
        hint = "Договір, за яким виник борг"
    )]
    pub contract: Ref<Contract>,
    #[field(
        label = "Спосіб визнання",
        facet = "Підстава",
        default_value(json!(AcknowledgementKind::ReconciliationAct.code()))
    )]
    pub acknowledgement_kind: AcknowledgementKind,
    #[field(
        label = "Дата визнання",
        facet = "Підстава",
        hint = "День, коли боржник підписав акт чи лист або сплатив частину боргу"
    )]
    pub acknowledged_on: Date,
    #[field(label = "Сума", hint = "Сума боргу, яку назвав боржник, у гривнях")]
    pub amount: Amount,
    #[field(
        label = "Документ-підтвердження",
        facet = "Підстава",
        hint = "Назва, номер і дата: акт звірки, гарантійний лист, платіжна інструкція"
    )]
    pub evidence: Option<String>,
    #[field(
        label = "Стан",
        facet = "Підтвердження визнання",
        outcomes(&[
            (AcknowledgementState::Recorded.code(), ValueOutcome::Pending),
            (AcknowledgementState::Confirmed.code(), ValueOutcome::Done),
        ]),
        default_value(json!(AcknowledgementState::Recorded.code())),
        hint = "Позовна давність починається заново лише в стані «Визнання підтверджено»"
    )]
    pub state: AcknowledgementState,
    #[field(
        label = "Хто підписав від боржника",
        facet = "Підтвердження визнання",
        hint = "Посада, прізвище та ім'я підписанта"
    )]
    pub signatory: Option<String>,
    #[field(
        label = "Повноваження підписанта",
        facet = "Підтвердження визнання",
        hint = "Статут, запис у ЄДР, довіреність: номер, дата, строк дії"
    )]
    pub signatory_authority: Option<String>,
    #[field(
        label = "Первинні документи боргу",
        facet = "Підстава",
        hint = "Накладні, акти, рахунки, що підтверджують борг: номери й дати"
    )]
    pub primary_documents: Option<String>,
    #[field(
        label = "Хто підтвердив підставу",
        facet = "Підтвердження визнання",
        hint = "Юрист чи керівник, який перевірив повноваження, зміст, первинні документи й дату визнання"
    )]
    pub confirmed_by: Option<String>,
}

/// The totals: the debt acknowledged.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct DebtAcknowledgementTotals {
    #[field(no_meta, default)]
    pub total: Amount,
}
