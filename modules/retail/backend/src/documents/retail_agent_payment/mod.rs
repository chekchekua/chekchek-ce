//! «Оплата через платіжного агента» (`retail.agent_payment`): a payment agent's (payment
//! aggregator's) register for one day, listing the buyers who paid the agent for their orders. The
//! buyer's obligation is settled (the agent receives the money for the seller), but the money is
//! not on the seller's account yet:
//!
//! | Dt | Ct | amount |
//! |---|---|---|
//! | 377 [агент, договір] (`policy.retail.paymentAgentAccount`) | 361 [покупець, договір] | the part up to the buyer's debt |
//! | 377 [агент, договір] | 681 [покупець, договір] | the rest, an advance received |
//!
//! * The money held by the agent is a claim on the agent, not cash in transit (Інструкція № 291,
//!   рах. 33 — «грошові суми, внесені в каси банків, ощадні каси або поштові відділення»;
//!   субрахунок 377 — «розрахунки з іншими дебіторами»): the balance of 377 at the end of a month
//!   is the agent's debt (баланс, р. 1155).
//! * The payment to the agent is not a first event of VAT (п. 187.1 «а» ПКУ — «дата зарахування
//!   коштів … на рахунок платника податку»). The document writes the event `AGENT_HELD`
//!   (`module_sdk_ledger::vat::cover::Cover::hold`): a shipment settled with this money is the
//!   first event for its whole amount (its VAT goes to 641, not against 643). For money not settled
//!   by a shipment, the first event is the agent's crediting («Надходження від платіжного агента»,
//!   `retail.agent_settlement`).
//!
//! **A fiscal receipt on the day of the payment** (the header flag `fiscalReceiptOnPayment`): a
//! supply «з використанням кредитних або дебетових карток» has its own events, the tax invoice or
//! «дата виписування відповідного рахунка (товарного чека), залежно від того, яка подія відбулася
//! раніше» (п. 187.5 ПКУ, a special norm); the crediting of the money is not one of them. With the
//! flag, the payment to the agent is the first event on its date, as the money of a bank receipt
//! is: the event `PAYMENT`, with the VAT of its advance part on Дт 643 Кт 641; the agent's
//! crediting then finds nothing held and makes no new event. The tax invoice on such an advance
//! keeps the same kind as without the flag (type 02 for a non-payer; ЗІР 101.16 № 43050: no tax
//! invoice of the daily totals on an advance); only its date changes. The ДПС (ЗІР 101.06 № 40960)
//! names the day of the crediting instead, so the document warns the accountant
//! ([`RetailAgentPaymentType::check`]).
//!
//! A delivery service's collection (cash on delivery, «Звіт служби доставки») posts the same way as
//! a payment without the flag ([`post_held`]).

/// Print forms of the document.
pub mod print {
    pub mod retail_agent_payment_register;
}

mod held;

pub(crate) use held::{Accrued, AgentClaim, Deal, HeldPayment, post_held};

use std::collections::BTreeMap;

use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::meta::PartyRole;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldSet, Kind, Ref, TableSet,
    TypedRow,
};

use super::common::{path, row_msg};
use crate::model::policy::RetailPolicy;
use crate::rules::notices::RetailNotice;
use module_sdk_ledger::notice::Notice;

module_sdk_ledger::document_kind!(
    /// «Оплата через платіжного агента».
    pub RetailAgentPayment = "retail.agent_payment"
);
module_sdk_ledger::typed_document!(
    RetailAgentPayment => header = AgentPaymentHeader, tables = AgentPaymentTables, totals = AgentPaymentTotals
);

/// Code of the document type.
pub const RETAIL_AGENT_PAYMENT: &str = RetailAgentPayment::CODE;

/// The kinds of the contract with a payment agent: a service the organization buys, or another
/// contract.
pub const AGENT_CONTRACTS: &[&str] = &[
    module_sdk_ledger::core_catalogs::CONTRACT_KIND_OTHER,
    module_sdk_ledger::core_catalogs::CONTRACT_KIND_PURCHASE,
];

pub(super) const PAYMENTS_LABEL: &str = "Оплати покупців";

/// The header: the payment agent and the contract with it.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct AgentPaymentHeader {
    #[field(
        label = "Платіжний агент",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.agent_contract.name()),
        hint = "Агрегатор платежів (LiqPay, Portmone, маркетплейс), який приймає оплати покупців для організації",
        party(role = crate::model::roles::PAYMENT_AGENT, extra)
    )]
    pub agent: Ref<Counterparty>,
    #[field(
        label = "Договір з агентом",
        ctor = module_sdk_ledger::core_catalogs::contract_ref(Self::F.agent.name(), AGENT_CONTRACTS)
    )]
    pub agent_contract: Ref<Contract>,
    /// The shop issued the fiscal receipt on the day of the payment, so the payment is the VAT
    /// first event (п. 187.5 ПКУ).
    #[field(
        label = "Фіскальний чек видано в день оплати",
        hint = FISCAL_RECEIPT_HINT
    )]
    pub fiscal_receipt_on_payment: bool,
}

/// The hint of the «Фіскальний чек видано в день оплати» flag.
const FISCAL_RECEIPT_HINT: &str =
    "ПЗ з ПДВ — датою оплати (п. 187.5 ПКУ), не за ЗІР 101.06 № 40960";

/// The warning on a document with the flag: the program does not follow ЗІР 101.06 № 40960.
pub(crate) const FISCAL_RECEIPT_WARNING: &str = "Податкові зобов'язання з ПДВ визначено датою оплати з фіскальним чеком (п. 187.5 ПКУ: дата товарного чека, якщо вона раніша). ДПС у ЗІР 101.06 № 40960 для платіжних систем називає дату зарахування коштів на рахунок продавця — програма діє за п. 187.5 ПКУ";

/// A buyer's payment of an order to the agent.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct AgentPaymentLine {
    #[field(
        label = "Покупець",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.contract.name()),
        party(role = PartyRole::BUYER, settles)
    )]
    pub counterparty: Ref<Counterparty>,
    #[field(
        label = "Договір",
        ctor = module_sdk_ledger::core_catalogs::contract_ref(Self::F.counterparty.name(), module_sdk_ledger::core_catalogs::SALE_CONTRACTS)
    )]
    pub contract: Ref<Contract>,
    #[field(label = "Замовлення", hint = "Номер замовлення в реєстрі агента")]
    pub order: Option<String>,
    #[field(
        label = "Сума",
        hint = "Сума, яку покупець заплатив агентові (повна ціна замовлення)"
    )]
    pub amount: Amount,
}

/// The tables: the payments.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct AgentPaymentTables {
    #[table(label = PAYMENTS_LABEL)]
    pub buyer_payments: Vec<AgentPaymentLine>,
}

/// The totals (`fill`).
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct AgentPaymentTotals {
    #[field(no_meta)]
    pub total: Option<Amount>,
}

/// The side of the settlements with a payment agent: the account of the policy
/// (`retail.paymentAgentAccount`, 377) with the subconto «агент, договір».
pub(crate) fn agent_side(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    account: &str,
    agent: Ref<Counterparty>,
    contract: Ref<Contract>,
) -> Result<[Option<String>; 3]> {
    let chart = ctx.chart()?;
    Ok(module_sdk_ledger::analytics::resolve::slots_of(
        &chart,
        account,
        &[
            (Counterparty::CODE, agent.to_string()),
            (Contract::CODE, contract.to_string()),
        ],
    ))
}

pub struct RetailAgentPaymentType;

impl DocumentType for RetailAgentPaymentType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            RETAIL_AGENT_PAYMENT,
            "Оплата через платіжного агента",
            "Оплати через платіжних агентів",
        )
        .keywords(&[
            "еквайринг",
            "оплата карткою",
            "оплата на сайті",
            "інтернет-магазин",
        ])
        .total_labels(&[module_sdk_ledger::meta::total_labels::TOTAL])
        .moves(&[
            module_sdk_ledger::settlements::REGISTER,
            module_sdk_ledger::vat::VAT_EVENTS,
        ])
        .number_prefix("ОПА-")
        .printable()
        .header_of::<AgentPaymentHeader>()
        .tables_of::<AgentPaymentTables>()
    }

    /// With the «Фіскальний чек видано в день оплати» flag, warns that the program does not follow
    /// ЗІР 101.06 № 40960 (a secondary source).
    fn check(
        &self,
        _ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        if AgentPaymentHeader::read_draft(&doc.header)
            // saturate(input): `check` reads a form, a card or a draft before it is saved; the
            // generic check on save reports a malformed field
            .value
            .fiscal_receipt_on_payment
            // saturate: a blank flag is not set, as a new document shows it
            .unwrap_or_default()
        {
            out.notice(Notice::on(
                RetailNotice::AgentReceiptDate,
                FieldError::new(
                    AgentPaymentHeader::F.fiscal_receipt_on_payment.name(),
                    FISCAL_RECEIPT_WARNING,
                ),
            ));
        }
        Ok(())
    }

    fn fill(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let total: Amount = doc
            .table_draft(AgentPaymentTables::F.buyer_payments)
            // saturate(input): `fill` reads a form, a card or a draft before it is saved; the
            // generic check on save reports a malformed field
            .value
            .iter()
            // saturate: a payment without an amount adds nothing to the total; its row is refused
            .map(|r| r.amount.unwrap_or_default())
            .sum();
        doc.totals.write(AgentPaymentTotals::F.total, total);
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let h = AgentPaymentHeader::read(&doc.header)?;
        let rows = AgentPaymentTables::read(&doc.tables)?.buyer_payments;
        let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
        let account = policy.payment_agent_account();
        let agent = AgentClaim {
            account,
            subs: agent_side(ctx, account, h.agent, h.agent_contract)?,
        };
        let held: Vec<HeldPayment> = rows
            .into_iter()
            .map(|r| HeldPayment {
                deal: Deal {
                    counterparty: r.counterparty,
                    contract: r.contract,
                },
                amount: r.amount,
                content: match r.order.as_deref().map(str::trim) {
                    Some(o) if !o.is_empty() => format!("замовлення {o}, {}", doc.number),
                    Some(_) | None => doc.number.clone(),
                },
            })
            .collect();
        let mut set = MovementSet::new();
        post_held(
            ctx,
            doc,
            &agent,
            &held,
            &BTreeMap::new(),
            h.fiscal_receipt_on_payment,
            &mut set,
        )?;
        Ok(set)
    }
}

/// The invariants: at least one payment, positive amounts.
impl DocInvariants for RetailAgentPayment {
    type Reading = DocDraft<RetailAgentPayment>;

    fn check_reads(
        draft: &Self::Reading,
        _ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        draft.strict_problems()?;
        check_payments(
            &draft.tables.buyer_payments,
            AgentPaymentTables::F.buyer_payments.name(),
            errors,
        );
        Ok(())
    }
}

/// Checks the payment rows of buyers: at least one, and every amount positive (the error texts of
/// both documents of a payment agent).
pub(crate) fn check_payments(
    rows: &[<AgentPaymentLine as FieldSet>::Draft],
    table: &str,
    errors: &mut Vec<FieldError>,
) {
    if rows.is_empty() {
        errors.push(FieldError::new(
            table,
            "Додайте оплати покупців, прийняті агентом",
        ));
    }
    for (i, r) in rows.iter().enumerate() {
        if !r.amount.is_some_and(|value| value.is_positive()) {
            errors.push(FieldError::new(
                path(table, i, AgentPaymentLine::F.amount),
                row_msg(PAYMENTS_LABEL, i, "сума має бути більшою за нуль"),
            ));
        }
    }
}

/// Registers the document type.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(RetailAgentPaymentType)
        .place(crate::model::MODULE, 80)
        // The buyers' payments settle their debts and advances.
        .legal_paths(module_sdk_ledger::settlements::register::RULES)
        .typed::<RetailAgentPayment>()
        .invariants();
}

/// Registers the print forms of the document.
pub(super) fn register_print_forms(m: &mut ModuleBuilder<'_>) {
    m.print_form(print::retail_agent_payment_register::AgentPaymentRegister);
}
