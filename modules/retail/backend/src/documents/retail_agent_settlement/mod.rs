//! «Надходження від платіжного агента» (`retail.agent_settlement`): a payment agent (an aggregator,
//! a delivery service) credits to the seller's bank account the buyers' money it received, less the
//! fee it withholds.
//!
//! | Dt | Ct | amount |
//! |---|---|---|
//! | 311 [рахунок, «Надходження від реалізації»] | 377 [агент, договір] | the money credited = payments − fee |
//! | 93 [Комісія платіжних агентів] (the account of the expense item) | 377 [агент, договір] | the fee withheld, netted against the agent's counterclaim (ЦКУ ст. 601); «комісійні винагороди … торговим агентам» (П(С)БО 16 п. 19) |
//! | 643 [покупець, договір] | 641 [ПДВ] | the VAT on the part of the payments that is a new first event (an advance) |
//!
//! VAT (п. 187.1 «а» ПКУ: «дата зарахування коштів від покупця … на рахунок платника податку», ЗІР
//! 101.06 № 40960): the crediting is the first event of the buyers' money that no shipment has
//! settled yet, on the date of the crediting and **of the whole contract value the buyer paid**.
//! The fee withheld does not lower the base (п. 188.1), it is a netting of the agent's claim. The
//! document writes the event `AGENT_CREDIT` per buyer's contract
//! (`module_sdk_ledger::vat::cover::Cover::credit`); «Сформувати ПН» makes the tax invoice on the
//! advance. A shipment that came before the crediting was itself the first event, so there is
//! nothing new then. The money for a supply exempt from VAT (a contract «без ПДВ») is a first event
//! too, without VAT and without the entry (п. 201.7 ПКУ makes no exception for it).
//!
//! A payment that the shop confirmed by a fiscal receipt on its day (п. 187.5 ПКУ) was the first
//! event on the date of the payment and is not money held: the crediting writes `AGENT_CREDIT` only
//! for money held and not credited yet ([`held_not_credited`]), so the money of such a payment is
//! counted once (the VAT control counts a credit as money received).

/// Print forms of the document.
pub mod print {
    pub mod retail_agent_settlement_note;
}

use std::collections::BTreeMap;

use module_sdk_ledger::analytics::resolve::slots_of;
use module_sdk_ledger::cash::{Holder, HolderKind, HolderRef, MoneyNature};
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel::{GrossAmount, Valued};
use module_sdk_ledger::kinds::{BankAccount, CashFlowItem, Contract, Counterparty, ExpenseItem};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::{VatDirection, VatEventKind, VatEventRecord};
use module_sdk_ledger::settlements::invoice_key;
use module_sdk_ledger::typed::{
    Account, DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldSet, FromBasis, Kind,
    Ref, RegisterRecord, Remainder, TableSet, Taken, TypedRow,
};
use module_sdk_ledger::vat::balance_kind::{kind_id, subs};
use module_sdk_ledger::vat::payment::{BuyerMoney, buyer_money};
use module_sdk_ledger::vat::{Kind643, OUT, VatEvent, VatRate, VatRates, liability};

use super::retail_agent_payment::{
    AGENT_CONTRACTS, AgentPaymentLine, Deal, PAYMENTS_LABEL, RetailAgentPayment, agent_side,
    check_payments,
};
use crate::model::items::{CUSTOMER_RECEIPTS, PAYMENT_AGENT_FEE_ITEM};
use crate::model::policy::RetailPolicy;
use crate::rules::notices::RetailNotice;
use module_sdk_ledger::notice::Notice;

module_sdk_ledger::document_kind!(
    /// «Надходження від платіжного агента».
    pub RetailAgentSettlement = "retail.agent_settlement"
);
module_sdk_ledger::typed_document!(
    RetailAgentSettlement => header = AgentSettlementHeader, tables = AgentSettlementTables, totals = AgentSettlementTotals
);

/// Code of the document type.
pub const RETAIL_AGENT_SETTLEMENT: &str = RetailAgentSettlement::CODE;

/// The header: the bank account credited, the agent, its contract, the fee withheld.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct AgentSettlementHeader {
    #[field(label = "Банківський рахунок")]
    pub bank_account: Ref<BankAccount>,
    #[field(
        label = "Платіжний агент",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.agent_contract.name()),
        hint = "Агрегатор платежів або служба доставки, що перерахувала кошти покупців",
        party(role = crate::model::roles::PAYMENT_AGENT, extra)
    )]
    pub agent: Ref<Counterparty>,
    #[field(
        label = "Договір з агентом",
        ctor = module_sdk_ledger::core_catalogs::contract_ref(Self::F.agent.name(), AGENT_CONTRACTS)
    )]
    pub agent_contract: Ref<Contract>,
    #[field(
        label = "Утримана комісія",
        hint = "Винагорода, яку агент утримав з переказу: база ПДВ покупця не зменшується (п. 188.1 ПКУ)",
        default
    )]
    pub withheld_fee: Amount,
    #[field(
        label = "Стаття витрат (комісія)",
        hint = "Типово — «Комісія платіжних агентів і служб доставки» (93)"
    )]
    pub fee_expense_item: Option<Ref<ExpenseItem>>,
}

/// The tables: the buyers' payments that the transfer covers (the rows of the agent's register,
/// filled «на підставі» «Оплати через платіжного агента»).
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct AgentSettlementTables {
    #[table(label = PAYMENTS_LABEL)]
    pub buyer_payments: Vec<AgentPaymentLine>,
}

/// The totals (`fill`).
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct AgentSettlementTotals {
    #[field(no_meta)]
    pub gross: Option<Amount>,
    #[field(no_meta)]
    pub fee: Option<Amount>,
    #[field(no_meta)]
    pub net: Option<Amount>,
    #[field(no_meta)]
    pub total: Option<Amount>,
}

/// The total of the payments in the rows, for `fill` and the form's warnings.
fn gross_of(doc: &Document) -> Amount {
    doc.table_draft(AgentSettlementTables::F.buyer_payments)
        // saturate(input): `fill` and the form's warnings read the document while it is being
        // typed; the generic check on save reports a malformed row amount
        .value
        .iter()
        // saturate: a payment without an amount adds nothing to the total; its row is refused
        .map(|r| r.amount.unwrap_or_default())
        .sum()
}

/// The expense item of the fee and its account (93 by default).
fn fee_expense(
    ctx: &dyn PostingReads,
    item: Option<Ref<ExpenseItem>>,
) -> Result<(Option<Ref<ExpenseItem>>, String)> {
    let item = match item {
        Some(r) => Some(r),
        None => ctx
            .catalog_by_code(ExpenseItem::CODE, PAYMENT_AGENT_FEE_ITEM)?
            .map(|c| Ref::new(c.id)),
    };
    let account = match item {
        Some(r) => ctx
            .catalog_item_opt(&r.id())?
            .map(|it| {
                it.data
                    .read(module_sdk_ledger::core_catalogs::ExpenseItemData::F.account)
            })
            .transpose()?
            .flatten()
            .map(|a| a.code().to_string())
            .filter(|a| !a.is_empty()),
        None => None,
    };
    Ok((
        item,
        account.unwrap_or_else(|| module_sdk_ledger::acc::SELLING_EXPENSES.code().to_string()),
    ))
}

pub struct RetailAgentSettlementType;

impl DocumentType for RetailAgentSettlementType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            RETAIL_AGENT_SETTLEMENT,
            "Надходження від платіжного агента",
            "Надходження від платіжних агентів",
        )
        .keywords(&["еквайринг", "відшкодування еквайрингу", "комісія платіжної системи"])
        .total_labels(&[
            ("gross", "Оплати покупців"),
            ("fee", "Утримана комісія"),
            ("net", "Зараховано на рахунок"),
            module_sdk_ledger::meta::total_labels::TOTAL,
        ])
        .moves(&[module_sdk_ledger::cash::REGISTER, module_sdk_ledger::vat::VAT_EVENTS])
        .number_prefix("НПА-")
        .printable()
        .based_on_type::<RetailAgentPayment>()
        // The crediting may come on the day of the payments or later, never before: there is
        // nothing to transfer until the buyers have paid the agent.
        .base_date(BaseDate::consumes(
            "агент перераховує кошти, які покупці заплатили за цим реєстром",
        ))
        .base_side_none("the register only fills the agent, its contract and the rows; the agent of the transfer is what the accounting reads")
        // The register only fills the agent and its contract: the money settles the balance of the
        // contract.
        .capability(module_sdk_ledger::Cap::Basis(module_sdk_ledger::caps::BasisDeal::Fills))
        .header_of::<AgentSettlementHeader>()
        .tables_of::<AgentSettlementTables>()
    }

    fn fill(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let gross = gross_of(doc);
        let fee = AgentSettlementHeader::read_draft(&doc.header)
            // saturate(input): `fill` reads a form, a card or a draft before it is saved; the
            // generic check on save reports a malformed field
            .value
            .withheld_fee
            // saturate: a transfer without a withheld fee has none
            .unwrap_or_default();
        let t = AgentSettlementTotals::F;
        doc.totals.write(t.gross, gross);
        doc.totals.write(t.fee, fee);
        doc.totals.write(t.net, gross - fee);
        doc.totals.write(t.total, gross - fee);
        Ok(())
    }

    /// A transfer larger than what the buyers paid the agent by the registers: a warning.
    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        // saturate(input): `check` reads a form, a card or a draft before it is saved; the generic
        // check on save reports a malformed field
        let h = AgentSettlementHeader::read_draft(&doc.header).value;
        let (Some(agent), Some(contract)) = (h.agent, h.agent_contract) else {
            return Ok(());
        };
        let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
        let account = policy.payment_agent_account();
        let subs = agent_side(ctx, account, agent, contract)?;
        // The agent (the first subconto of the account) as one key: a bounded read.
        let Some(first) = &subs[0] else {
            return Ok(());
        };
        let mut key = SubcontoKey::new(account, first);
        if let Some(s) = &subs[1] {
            key = key.sub2(s);
        }
        if let Some(s) = &subs[2] {
            key = key.sub3(s);
        }
        let held: Amount = ctx.account_net_of(&doc.org, &key, MomentBound::Before(doc.moment()))?;
        let gross = gross_of(doc);
        if gross > held {
            out.notice(Notice::on(RetailNotice::AgentPaymentsExceedHeld, FieldError::new(
                AgentSettlementTables::F.buyer_payments.name(),
                format!(
                    "Оплат у переказі {} більше, ніж обліковано за агентом на рахунку {} ({}): спершу введіть «Оплату через платіжного агента» за реєстром агента",
                    module_sdk_ledger::kernel::format_amount_ua(gross),
                    account,
                    module_sdk_ledger::kernel::format_amount_ua(held)
                ),
            )));
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let header = AgentSettlementHeader::read(&doc.header)?;
        let payments = AgentSettlementTables::read(&doc.tables)?.buyer_payments;
        let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
        let account = policy.payment_agent_account();
        let chart = ctx.chart()?;
        let vat = if ctx.is_vat_payer(&doc.org, doc.date)? {
            let rates = VatRates::on(ctx, doc.date)?;
            Some(PayerVat {
                standard: rates.standard()?,
                rates,
            })
        } else {
            None
        };
        let settlement = Settlement {
            ctx,
            doc,
            claim: Account::parse(account, &chart)?,
            agent: agent_side(ctx, account, header.agent, header.agent_contract)?,
            chart,
        };

        let gross: Amount = payments.iter().map(|payment| payment.amount).sum();
        let credited = settlement.by_deal(&payments)?;
        let mut set = MovementSet::new();
        settlement.credited(&header, gross, sale_vat(vat.as_ref(), &credited), &mut set)?;
        settlement.fee(&header, &mut set)?;
        if let Some(vat) = &vat {
            for of_deal in &credited {
                settlement.first_event(of_deal, vat, &mut set)?;
            }
        }
        Ok(set)
    }
}

/// The rates of a VAT payer on the date of the document.
struct PayerVat {
    rates: VatRates,
    standard: VatRate,
}

impl PayerVat {
    /// The VAT inside a sum at the basic rate.
    fn in_gross(&self, sum: Amount) -> Amount {
        self.rates
            .in_gross(self.standard, GrossAmount::from_amount(sum))
            .vat()
    }
}

/// The money of one buyer's contract in a transfer.
struct Credited {
    deal: Deal,
    transferred: Amount,
    /// What it is for the first event.
    money: Option<BuyerMoney>,
}

/// The VAT that the whole sale paid by the buyers contains for a VAT payer, at the basic rate (as in
/// the first event): the money for exempt supplies and under export contracts contains none.
fn sale_vat(vat: Option<&PayerVat>, credited: &[Credited]) -> Amount {
    let taxed = credited
        .iter()
        .filter(|of_deal| of_deal.money == Some(BuyerMoney::Taxed))
        .map(|of_deal| of_deal.transferred)
        .sum();
    // saturate: the sale of an organization that is no VAT payer contains no VAT
    vat.map_or(Amount::ZERO, |vat| vat.in_gross(taxed))
}

/// A transfer from a payment agent being posted.
struct Settlement<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    chart: Chart,
    /// The account of the claim on the agent.
    claim: Account,
    /// The agent and the contract with it, the subconto of [`Self::claim`].
    agent: [Option<String>; 3],
}

impl Settlement<'_, '_> {
    /// The money of the buyers on the bank account, less the fee withheld.
    fn credited(
        &self,
        header: &AgentSettlementHeader,
        gross: Amount,
        vat: Amount,
        set: &mut MovementSet,
    ) -> Result<()> {
        let ctx = self.ctx;
        let holder = Holder::load(
            ctx,
            HolderKind::Bank,
            &self.doc.org,
            HolderRef::new(header.bank_account.id()),
        )?;
        let receipts = ctx.require_catalog_by_code(CashFlowItem::CODE, CUSTOMER_RECEIPTS)?;
        let net = gross - header.withheld_fee;
        if net.is_zero() {
            return Ok(());
        }

        let mut entry = GlEntry::between(
            Account::parse(&holder.gl, &self.chart)?,
            self.claim.clone(),
            net,
        )
        .content(self.content("Зарахування коштів покупців від платіжного агента"));
        entry.dr_sub = slots_of(
            &self.chart,
            &holder.gl,
            &[
                (BankAccount::CODE, holder.id.to_string()),
                (CashFlowItem::CODE, receipts.id.to_string()),
            ],
        );
        entry.cr_sub = self.agent.clone();
        set.entry(entry);

        // The buyers' money that the agent credits: the income is the whole sale on the date of the
        // crediting, including the fee withheld (ЗІР № 42841). A single tax payer's income is
        // without the VAT of the sale (п. 292.1 ПКУ).
        set.regs.extend(holder.cash_movement(
            1,
            Valued::in_uah(net),
            MoneyNature::AgentCredit.facts().gross(Some(gross)).vat(vat),
        )?);
        Ok(())
    }

    /// The fee that the agent withheld from the transfer.
    fn fee(&self, header: &AgentSettlementHeader, set: &mut MovementSet) -> Result<()> {
        if !header.withheld_fee.is_positive() {
            return Ok(());
        }
        let (item, account) = fee_expense(self.ctx, header.fee_expense_item)?;
        let mut entry = GlEntry::between(
            Account::parse(&account, &self.chart)?,
            self.claim.clone(),
            header.withheld_fee,
        )
        .content(self.content("Комісія, утримана платіжним агентом з переказу (ЦКУ ст. 601)"));
        if let Some(item) = item {
            entry = entry.dr_by_kind(&self.chart, [(ExpenseItem::CODE, item.id())]);
        }
        entry.cr_sub = self.agent.clone();
        set.entry(entry);
        Ok(())
    }

    /// The money of the buyers by their contracts, of the whole contract value paid.
    fn by_deal(&self, payments: &[AgentPaymentLine]) -> Result<Vec<Credited>> {
        let mut by_deal: BTreeMap<Deal, Amount> = BTreeMap::new();
        for payment in payments {
            let deal = Deal {
                counterparty: payment.counterparty,
                contract: payment.contract,
            };
            *by_deal.entry(deal).or_default() += payment.amount;
        }
        let (org, date) = (&self.doc.org, self.doc.date);
        by_deal
            .into_iter()
            .map(|(deal, transferred)| {
                let money = buyer_money(self.ctx, org, date, deal.counterparty, deal.contract)?;
                Ok(Credited {
                    deal,
                    transferred,
                    money,
                })
            })
            .collect()
    }

    /// The first event of the money credited (п. 187.1 «а» ПКУ) of one buyer's contract.
    fn first_event(&self, of_deal: &Credited, vat: &PayerVat, set: &mut MovementSet) -> Result<()> {
        let (ctx, doc) = (self.ctx, self.doc);
        let Deal {
            counterparty,
            contract,
        } = of_deal.deal;
        let Some(money) = of_deal.money else {
            return Ok(());
        };
        let before = MomentBound::Before(doc.moment());
        // A payment confirmed by a fiscal receipt on its day is no money held.
        let held = held_not_credited(ctx, &doc.org, &counterparty, &contract, before)?;
        let paid = of_deal.transferred.min_of(held);
        if !paid.is_positive() {
            return Ok(());
        }
        let event = VatEvent::new(OUT, "AGENT_CREDIT").party(counterparty.id(), contract.id());
        if money == BuyerMoney::Exempt {
            let exempt = event
                .amounts(paid, Amount::ZERO)
                .rate(&vat.rates, VatRate::Exempt.code());
            set.movement(exempt.movement());
            return Ok(());
        }

        // The part that no shipment settled earlier is an advance; its VAT becomes a liability on
        // the date of the crediting (Дт 643 Кт 641).
        let paid_vat = vat.in_gross(paid);
        let advance = liability::first_event_of_credit(
            ctx,
            &doc.org,
            (
                &counterparty.id(),
                &contract.id(),
                invoice_key(ctx, doc, counterparty)?,
            ),
            before,
            paid,
        )?;
        // рядок 1 of the declaration: «ПДВ авансу»
        let kind = kind_id(ctx, Kind643::Advance)?;
        let liability = liability::advance(
            subs(counterparty, contract, &kind),
            liability::share(paid_vat, advance, paid),
            liability::vat_tax_id(ctx)?.as_deref(),
            self.content("Податкові зобов'язання з ПДВ з авансу, зарахованого платіжним агентом"),
        );
        if let Some(entry) = liability {
            set.entry(entry);
        }
        set.movement(
            event
                .amounts(paid, paid_vat)
                .rate(&vat.rates, vat.standard.code())
                .movement(),
        );
        Ok(())
    }

    fn content(&self, what: &str) -> String {
        format!("{what}, {}", self.doc.number)
    }
}

/// The money of a buyer's contract that a payment agent received for the seller and has not
/// credited yet: the contract's events `AGENT_HELD` less its events `AGENT_CREDIT` before `before`,
/// not below zero. A payment confirmed by a fiscal receipt on its day writes `PAYMENT`, not
/// `AGENT_HELD`, so its crediting is not an event of VAT.
fn held_not_credited(
    ctx: &dyn PostingReads,
    org: &Id,
    counterparty: &Ref<Counterparty>,
    contract: &Ref<Contract>,
    before: MomentBound,
) -> Result<Amount> {
    let f = VatEventRecord::F;
    let movements = ctx.movements(
        &MovementQuery::new(VatEventRecord::CODE, *org)
            .filter(
                DimFilter::new()
                    .dim(f.counterparty, counterparty)
                    .dim(f.contract, contract)
                    .dim(f.direction, &VatDirection::Out)
                    .is_in(
                        f.event.name(),
                        [
                            VatEventKind::AgentHeld.code(),
                            VatEventKind::AgentCredit.code(),
                        ],
                    ),
            )
            .through(before),
    )?;
    let mut held = Amount::ZERO;
    for m in movements {
        let e = VatEventRecord::from_movement(&m)?;
        let signed = if m.sign < 0 {
            -e.amount_with_vat
        } else {
            e.amount_with_vat
        };
        match e.event {
            VatEventKind::AgentHeld => held += signed,
            VatEventKind::AgentCredit => held -= signed,
            // The filter reads only the two events of an agent.
            VatEventKind::Shipment
            | VatEventKind::Payment
            | VatEventKind::Return
            | VatEventKind::MinBase
            | VatEventKind::Conditional
            | VatEventKind::NotObject
            | VatEventKind::NotObjectUse
            | VatEventKind::PartialUse
            | VatEventKind::ExemptUse
            | VatEventKind::PriceIncrease
            | VatEventKind::AssetLiquidation
            | VatEventKind::PayableWriteOff
            | VatEventKind::DocumentCredit => {}
        }
    }
    Ok(held.max_of(Amount::ZERO))
}

/// The invariants: the payments of the buyers, a fee within them.
impl DocInvariants for RetailAgentSettlement {
    type Reading = DocDraft<RetailAgentSettlement>;

    fn check_reads(
        draft: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        draft.strict_problems()?;
        // The agent credits hryvnias, so the buyers' money is on a hryvnia account.
        if let Some(bank) = draft.header.bank_account {
            let holder = Holder::load(
                ctx,
                HolderKind::Bank,
                &draft.doc.org,
                module_sdk_ledger::cash::HolderRef::new(bank.id()),
            )?;
            if holder.currency != module_sdk_ledger::kernel::Currency::UAH.as_str() {
                errors.push(FieldError::new(
                    AgentSettlementHeader::F.bank_account.name(),
                    format!(
                        "Рахунок «{}» ведеться у валюті {}: платіжний агент зараховує кошти покупців у гривні — оберіть гривневий рахунок",
                        holder.name, holder.currency
                    ),
                ));
            }
        }
        let rows = &draft.tables.buyer_payments;
        check_payments(rows, AgentSettlementTables::F.buyer_payments.name(), errors);
        // saturate: a payment without an amount adds nothing to the total; its row is refused
        let gross: Amount = rows.iter().map(|r| r.amount.unwrap_or_default()).sum();
        // saturate: a transfer without a withheld fee has none
        let fee = draft.header.withheld_fee.unwrap_or_default();
        let f = AgentSettlementHeader::F.withheld_fee.name();
        if fee.is_negative() {
            errors.push(FieldError::new(f, "Комісія не може бути від'ємною"));
        } else if !rows.is_empty() && fee > gross {
            errors.push(FieldError::new(
                f,
                format!(
                    "Комісія {} не може перевищувати суму оплат покупців у переказі {}",
                    module_sdk_ledger::kernel::format_amount_ua(fee),
                    module_sdk_ledger::kernel::format_amount_ua(gross)
                ),
            ));
        }
        Ok(())
    }
}

/// «Надходження від платіжного агента» на підставі «Оплати через платіжного агента»: the agent,
/// its contract and the payments of the register not transferred yet.
impl FromBasis<RetailAgentPayment> for RetailAgentSettlement {
    fn from_basis(
        basis: &DocDraft<RetailAgentPayment>,
        taken: &Taken,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let h = AgentSettlementHeader::F;
        doc.header.write_opt(h.agent, basis.header.agent);
        doc.header
            .write_opt(h.agent_contract, basis.header.agent_contract);
        let left = taken.rest(|took| payments_left(&basis.tables.buyer_payments, took))?;
        let f = AgentPaymentLine::F;
        let rows: Vec<Row> = basis
            .tables
            .buyer_payments
            .iter()
            .zip(left.get())
            .filter(|(r, left)| r.amount.is_none() || left.is_positive())
            .map(|(r, left)| {
                let mut row = Row::new();
                row.write_opt(f.counterparty, r.counterparty);
                row.write_opt(f.contract, r.contract);
                row.write_opt(f.order, r.order.clone());
                row.write_opt(f.amount, r.amount.map(|_| *left));
                row
            })
            .collect();
        *doc.rows_mut(AgentSettlementTables::F.buyer_payments.name()) = rows;
        Ok(left.map(|_| ()))
    }
}

/// What the agent has not transferred yet of every payment of the register `paid`: the payment less
/// what the posted transfers on the register (`took`) credited for the same buyer, contract and
/// order.
fn payments_left(
    paid: &[<AgentPaymentLine as FieldSet>::Draft],
    took: &[Document],
) -> Result<Vec<Amount>> {
    let table = AgentSettlementTables::F.buyer_payments;
    let mut credited: Vec<<AgentPaymentLine as FieldSet>::Draft> = Vec::new();
    for doc in took
        .iter()
        .filter(|d| d.doc_type == RetailAgentSettlement::CODE)
    {
        credited.extend(doc.table_draft(table).strict()?);
    }
    Ok(paid
        .iter()
        .map(|payment| {
            let Some(mut left) = payment.amount else {
                return Amount::ZERO;
            };
            for c in credited.iter_mut().filter(|c| {
                (c.counterparty, c.contract, &c.order)
                    == (payment.counterparty, payment.contract, &payment.order)
            }) {
                let Some(had) = c.amount else { continue };
                let used = had.min_of(left);
                left -= used;
                c.amount = Some(had - used);
            }
            left
        })
        .collect())
}

/// Registers the document type.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(RetailAgentSettlementType)
        .place(crate::model::MODULE, 81)
        // The money credited to the bank account.
        .legal_paths(module_sdk_ledger::cash::register::RULES)
        .typed::<RetailAgentSettlement>()
        .invariants()
        .based_on::<RetailAgentPayment>();
}

/// Registers the print forms of the document.
pub(super) fn register_print_forms(m: &mut ModuleBuilder<'_>) {
    m.print_form(print::retail_agent_settlement_note::AgentSettlementNote);
}
