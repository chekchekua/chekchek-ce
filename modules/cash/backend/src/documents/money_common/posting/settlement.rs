//! Payments and refunds of customers and suppliers (`CUSTOMER_PAYMENT`, `SUPPLIER_PAYMENT`,
//! `CUSTOMER_REFUND`, `SUPPLIER_REFUND`).
//!
//! The posting reads the `settlements` balance of the contract just before the document and splits
//! the amount: the part up to the debt closes the debt (Дт 311 Кт 361, Дт 631 Кт 311), and the rest
//! becomes an advance (Кт 681, Дт 371). Refunds work the other way round: they first return the
//! open advance (Дт 681 / Кт 371), and only the rest changes the debt. VAT first events
//! (`vat_events`, event `payment`) are written for customer payments (out) and payments to
//! VAT-paying suppliers (in) of a VAT-paying organization. Their refunds write the same events as
//! an expense (`sign = −1`), and mod-vat issues the decreasing adjustment from the lowered
//! first-event cover (п. 192.1 ПКУ).
//!
//! * one rule of the core, `module_sdk_ledger::vat::payment::payment_direction`, decides whether a
//!   payment is a first event and in which direction: an advance from a non-resident or under an
//!   export contract is not the first event (the tax liability of export arises on the date of the
//!   customs declaration, п. 187.1 ПКУ, ставка 0 % пп. 195.1.1 ПКУ), nor is a payment to a supplier
//!   who is not a VAT payer on its date;
//! * «Інше надходження» / «Інше списання» on the account of the settlements of a contract
//!   ([`Chosen`], tr-c-01) is the same payment for the contract: only its account is the one the
//!   accountant chose;
//! * a payment that settles a currency debt declares it on its `settlements` movement
//!   (`module_sdk_ledger::fx::debt::DebtValue::Rate`): the calculator's `fx_settlement` books the
//!   exchange difference of the settled part on its date (П(С)БО 21 п. 7–8), by the final
//!   chronology of the contract; the form shows it before posting through the same functions
//!   (`module_sdk_ledger::settlements::fx`).

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{CashFlowActivity, ContractData};
use module_sdk_ledger::fx::debt::DebtValue;
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::{CurAmount, Currency, GrossAmount, Percent, Valued};
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::ResValue;
use module_sdk_ledger::settlements::payments;
use module_sdk_ledger::settlements::{fx as fx_settlement, fx::FxDifference};
use module_sdk_ledger::typed::{Ref, TypedRow};
use module_sdk_ledger::vat::attrs;
use module_sdk_ledger::vat::attrs::VatEventAttrs;
use module_sdk_ledger::vat::payment;
use module_sdk_ledger::vat::{
    Kind643, PaymentVatRate, VatEvent, VatRates, balance_kind, liability,
};
use module_sdk_ledger::{
    settlements,
    settlements::{
        ContractSide, DealKey, KeyedBalances, SettlementAccounts, SettlementKey, SettlementRecord,
        Side, SplitValued,
    },
};

use super::{Input, Plan, SettlementBalance, cash_flow};
use crate::documents::money_common::exempt_advance;
use crate::documents::money_common::paid_vat::PaidGoods;
use crate::documents::money_common::shared::{MoneyShared, PaymentRate};
use crate::documents::money_common::vat_fields;
use crate::model::ops::{Direction, Op, contract_cash_flow};

/// The activity of the contract of a document, from the field «Вид діяльності» of its card; a blank
/// one is operating, the default of the field (НП(С)БО 4). A value outside the list is an error
/// that names the card, and so is a contract that the document names but the database does not
/// have.
pub(super) fn contract_activity(
    ctx: &dyn BoundedReads,
    contract: Ref<Contract>,
) -> Result<CashFlowActivity> {
    let card = ctx.catalog_item_opt(&contract.id())?.ok_or_else(|| {
        Error::internal(format!("договору {} документа немає в базі", contract.id()))
    })?;
    Ok(card
        .data
        .read(ContractData::F.activity)
        .map_err(|e| crate::documents::common::in_card("договору", &card.name, e))?
        // saturate: a blank «Вид діяльності» of a contract is operating, the default of the field (НП(С)БО 4)
        .unwrap_or(CashFlowActivity::Operating))
}

/// The account of a buyer's debts outside the `settlements` register that a customer payment closes
/// (the sale of a non-current asset, `asset_disposal`).
const OTHER_DEBTORS: &str = acc::OTHER_DEBTORS.code();

/// The debit balance of 377 under the contract at `at` (the bound of the split, so a new document
/// sees the debt of its own day as its posting will), capped at `rest` (the part of the payment
/// above the debt in the register). Only for a contract with a buyer («З покупцем»,
/// «Інший»): 377 of a loan issued belongs to the register of mod-finance.
fn other_debtors_debt(
    ctx: &dyn BoundedReads,
    doc: &Document,
    cp: Ref<Counterparty>,
    contract: Ref<Contract>,
    (rest, at): (Amount, MomentBound),
) -> Result<Amount> {
    if !rest.is_positive() {
        return Ok(Amount::ZERO);
    }
    let kind = match ctx.catalog_item_opt(&contract.id())? {
        Some(c) => c.data.read(ContractData::F.kind)?,
        None => None,
    };
    // A contract without its kind (or not found) is no sale contract.
    let is_sale = kind.is_some_and(|k| settlements::SALE_CONTRACTS.contains(&k.as_str()));
    if !is_sale {
        return Ok(Amount::ZERO);
    }

    // The key of 377: the counterparty, narrowed by the contract.
    let key = SubcontoKey::new(OTHER_DEBTORS, cp).sub2(contract);
    let debt = ctx.account_net_of(&doc.org, &key, at)?;
    Ok(if debt.is_positive() {
        debt.min_of(rest)
    } else {
        Amount::ZERO
    })
}

/// «Інше надходження» / «Інше списання» whose corresponding account holds the settlements of a
/// contract of supply (`module_sdk_ledger::settlements::contract_side`, tr-c-01). The money goes as
/// a whole to the account the accountant chose, with its subconto and cash-flow item. Everything
/// the payment means for the contract is that of the settlement operation it equals
/// ([`Chosen::op`]): the debt and the advance by the settlements and 377, the VAT of an advance
/// received on 643, the VAT inside the settlements and the first event in `vat_events` (п. 187.1
/// «а», 198.2 ПКУ). Otherwise the postings of the next payment would see this money (the debt
/// closed) but the first-event cover would not (no `PAYMENT` event): the next payment would be an
/// advance with its VAT on 641, and its tax invoice «not needed».
pub(super) struct Chosen {
    /// The settlement operation the money equals: a customer's payment or its refund, a payment
    /// to a supplier or its refund (`module_sdk_ledger::settlements::payments::is_payment`).
    pub(super) op: Op,
    pub(super) party: ContractSide,
    pub(super) account: String,
    pub(super) subs: Vec<String>,
    pub(super) cash_flow: Option<Id>,
    pub(super) text: String,
    /// The movement of `settlements` that the side makes (for an account of the register); `None`
    /// for an account outside it (377 of a sale).
    pub(super) register: Option<RegMovement>,
}

/// An amount resource of a register movement (zero if absent).
fn movement_amount(m: &RegMovement, name: &str) -> Amount {
    m.values
        .iter()
        .find_map(|(n, v)| match v {
            ResValue::Amount(a) if n == name => Some(*a),
            ResValue::Amount(_) | ResValue::Qty(_) | ResValue::Int(_) => None,
        })
        // saturate: a movement without the resource moves none of it
        .unwrap_or(Amount::ZERO)
}

/// The settlement operation money `direction` on `side` of a contract equals.
pub(in crate::documents::money_common) fn settlement_op(side: Side, direction: Direction) -> Op {
    let paid = payments::is_payment(side, direction == Direction::In);
    match (side, paid) {
        (Side::Customer, true) => Op::CustomerPayment,
        (Side::Customer, false) => Op::CustomerRefund,
        (Side::Supplier, true) => Op::SupplierPayment,
        (Side::Supplier, false) => Op::SupplierRefund,
    }
}

/// Builds the legs, the `settlements` and `vat_events` movements, the split and the exchange
/// difference of a payment or a refund. With `chosen`, it does so for «Інша операція» on the
/// settlements of a contract (its one leg on the chosen account, no exchange difference).
pub(super) fn payment(
    i: &Input<'_>,
    settlements: SettlementBalance<'_>,
    fx_at: Option<MomentBound>,
    plan: &mut Plan,
    chosen: Option<&Chosen>,
) -> Result<()> {
    let settling = Settling::of(i, fx_at, chosen)?;
    if let Some(owed) = settling.demanded_overpayment()? {
        let party = (settling.party, settling.contract);
        return demanded_refund(i, settlements, fx_at, plan, party, owed);
    }

    let balance = settling.balance(settlements)?;
    let split = settling.split(&balance)?;
    let accounts = settling.accounts()?;
    settling.push_legs(&accounts, &split, plan)?;

    let vat = settling.vat(&balance, &split)?;
    let liability = settling.advance_liability(&balance, &split, &vat)?;
    plan.extra.extend(liability);
    let decrease = settling.refunded_advance_vat(&balance, &vat)?;
    plan.extra.extend(decrease);

    let settled_vat = settling.settled_vat(&balance, &split, &vat)?;
    let movement = settling.register_movement(&split, settled_vat, vat.amount)?;
    plan.regs.extend(movement);

    (plan.debt, plan.advance) = settling.debt_and_advance(&split)?;
    plan.fx = settling.fx_difference(&balance, &split, &accounts.advance)?;

    plan.regs.extend(settling.exempt_event(&vat)?);
    plan.regs.extend(settling.first_events(&vat)?);
    plan.vat = vat.amount;
    // The VAT of a refunded advance in a currency is that of its historical hryvnias, not of the
    // hryvnias the money is worth.
    plan.paid_vat = (vat.base == i.total.uah()).then_some(vat.amount);
    Ok(())
}

/// The money of a payment or a refund with the contract it settles.
struct Settling<'a> {
    i: &'a Input<'a>,
    chosen: Option<&'a Chosen>,
    /// The settlement operation: that of the document, or the one «Інша операція» equals.
    op: Op,
    side: Side,
    party: Ref<Counterparty>,
    contract: Ref<Contract>,
    vat_rates: VatRates,
    /// The bound of the ledger balances the exchange difference reads; `None` if the caller
    /// computes no difference.
    fx_at: Option<MomentBound>,
    /// The bound of the split and of the demanded overpayment: that of the exchange difference, or
    /// just before the document when the difference is not computed.
    balance_at: MomentBound,
}

/// What the money finds open under the contract just before the document.
struct OpenBalance {
    /// The deal the money refers to.
    deal: DealKey,
    /// What the VAT of the settled part is taken from.
    settles: Settles,
    /// The balance as the ledger keeps it: the debt and the advance on their accounts.
    parts: settlements::Balance,
    /// What the money covers first: the debt for a payment, the advance for a refund.
    covers: CurAmount,
}

/// The register balance whose VAT the money settles.
enum Settles {
    /// The one balance of a contract that keeps none by an invoice: its hryvnias and the VAT inside
    /// them.
    Contract { uah: Amount, vat: Amount },
    /// The balances by invoice. Money that names no invoice settles the debts of every deal, each
    /// with its own VAT; an advance of another deal does not lower it.
    Deals(KeyedBalances),
}

impl Settles {
    /// What the money of the `deal` settles: without a balance by an invoice, money that names none
    /// settles the contract as a whole.
    fn of(keyed: KeyedBalances, deal: DealKey) -> Settles {
        if deal != DealKey::Contract || !keyed.is_plain() {
            return Settles::Deals(keyed);
        }
        let whole = keyed.register();
        Settles::Contract {
            uah: whole.amount,
            vat: whole.vat,
        }
    }
}

/// The money split by what it settles.
struct MoneySplit {
    /// The open debt a payment closes, or the open advance a refund returns.
    covered: Valued,
    /// A buyer's debt on 377 that a payment closes ([`OTHER_DEBTORS`]).
    other_debtors: Valued,
    /// The rest: a new advance of a payment, a new debt of a refund.
    rest: Valued,
}

/// The accounts of the settlements with the party.
struct PartyAccounts {
    debt: String,
    advance: String,
}

/// The VAT of the money.
struct MoneyVat {
    /// What the money is worth for the first event of the contract.
    base: Amount,
    /// The part of [`MoneyVat::base`] that settles the open balance.
    covered_base: Amount,
    /// The rate of the document with its code; `None` for a rate without VAT.
    rate: Option<(Percent, &'static str)>,
    /// What the money pays for, while its rate is a rate with VAT: for a payment the goods of its
    /// base, for a refund the rates of the refunded advance. These rates give the VAT of the
    /// payment, of its advance and of its first event.
    goods: Option<PaidGoods>,
    amount: Amount,
    /// The direction of the first event (`module_sdk_ledger::vat::payment::payment_direction`);
    /// `None` if the money is not a first event.
    direction: Option<&'static str>,
}

impl<'a> Settling<'a> {
    fn of(
        i: &'a Input<'a>,
        fx_at: Option<MomentBound>,
        chosen: Option<&'a Chosen>,
    ) -> Result<Settling<'a>> {
        let op = match chosen {
            Some(c) => c.op,
            None => i.op,
        };
        let vat_rates = VatRates::on(i.ctx, i.doc.date)?;
        let Some(side) = op.side() else {
            return Err(Error::internal(format!(
                "операція «{}» — не розрахунки з контрагентом за договором",
                op.label()
            )));
        };
        let (party, contract) = match chosen {
            Some(c) => (Ref::new(c.party.counterparty), Ref::new(c.party.contract)),
            None => (
                i.doc.header.read_req(MoneyShared::F.counterparty)?,
                i.doc.header.read_req(MoneyShared::F.contract)?,
            ),
        };

        Ok(Settling {
            i,
            chosen,
            op,
            side,
            party,
            contract,
            vat_rates,
            fx_at,
            balance_at: match fx_at {
                Some(at) => at,
                None => MomentBound::Before(i.doc.moment()),
            },
        })
    }

    /// The settlements the money belongs to.
    fn key(&self) -> SettlementKey {
        SettlementKey {
            counterparty: self.party,
            contract: self.contract,
            side: self.side,
        }
    }

    /// Whether the money returns an advance received from a buyer.
    fn is_customer_refund(&self) -> bool {
        self.op == Op::CustomerRefund
    }

    /// An overpayment that the parties agreed to return in money lies on 685 («Вимога про
    /// повернення переплати» of trade): the refund settles it there with the exchange difference of
    /// a monetary item (НП(С)БО 21 п. 8), not the advance.
    fn demanded_overpayment(&self) -> Result<Option<Valued>> {
        if self.chosen.is_some() || !self.is_customer_refund() || !self.i.foreign {
            return Ok(None);
        }
        fx_settlement::demanded_overpayment(
            self.i.ctx,
            &self.i.doc.org,
            self.party,
            self.contract,
            holder_currency(self.i)?,
            self.balance_at,
        )
    }

    /// Reads the balance of the contract that the money settles.
    ///
    /// A buyer's money that refers to an invoice for payment settles the balance of that invoice
    /// (the debt of its supplies, the rest its advance), not the other deals of the contract
    /// (`engine::settlements::invoice`). So does our payment that names an invoice of the supplier.
    fn balance(&self, settlements: SettlementBalance<'_>) -> Result<OpenBalance> {
        let Input { ctx, doc, .. } = *self.i;
        let in_ledger = |whole| {
            settlements::with_ledger(ctx, &doc.org, doc.date, self.key(), whole, self.balance_at)
        };
        if let Some((deal, keyed)) =
            settlements::settled_balances(ctx, doc, self.key(), self.balance_at)?
        {
            let parts = keyed.settled(deal, in_ledger)?;
            return Ok(OpenBalance {
                deal,
                settles: Settles::of(keyed, deal),
                covers: self.covers(&parts),
                parts,
            });
        }
        // The settlements with a supplier that keep no balance by an invoice.
        let register = settlements(&settlements::filter(
            self.party.id(),
            self.contract.id(),
            self.side,
        ))?;
        let f = SettlementRecord::F;
        let uah = register.amount(f.amount.name())?;
        let cur = CurAmount::new(
            register.amount(f.cur_amount.name())?,
            module_sdk_ledger::fx::contract_currency_strict(ctx, self.contract)?,
        );
        // The split follows where the balance lies in the ledger: an overpayment entered on credit
        // 361 (debit 631) is settled on that account, not on the advance account, so its refund is
        // Дт 361 Кт 311 (Дт 311 Кт 631).
        let parts = in_ledger(settlements::Balance::of_register(uah, cur))?;
        Ok(OpenBalance {
            deal: DealKey::Contract,
            settles: Settles::Contract {
                uah,
                vat: register.amount(f.vat_amount.name())?,
            },
            covers: self.covers(&parts),
            parts,
        })
    }

    /// A payment covers the debt on the debt account; a refund covers the advance on the advance
    /// account. In the currency of the contract or in hryvnias (one currency with the money:
    /// `foreign`).
    fn covers(&self, parts: &settlements::Balance) -> CurAmount {
        let (debt, advance) = if self.i.foreign {
            let (debt, advance) = parts.ledger_split_cur();
            (debt.amount(), advance.amount())
        } else {
            parts.ledger_split_uah()
        };
        let open = if self.op.is_refund() { advance } else { debt };
        CurAmount::new(open, self.i.total.currency())
    }

    /// Splits the money into what it covers and the rest.
    ///
    /// A buyer's debt kept on 377 «Розрахунки з іншими дебіторами» under the contract (the sale of
    /// a non-current asset) is closed after the debt of the register and before an advance: Дт 311
    /// Кт 377, not an advance on 681 with the VAT of an advance (Інструкція № 291, субрах. 377,
    /// 681).
    fn split(&self, balance: &OpenBalance) -> Result<MoneySplit> {
        let Input {
            ctx, doc, total, ..
        } = *self.i;
        let SplitValued { covered, rest } =
            settlements::split_valued(total, balance.covers, &self.i.fx)?;

        // Only a hryvnia payment closes 377: zero for one in a currency.
        let other_debtors = if self.op == Op::CustomerPayment && !self.i.foreign {
            other_debtors_debt(
                ctx,
                doc,
                self.party,
                self.contract,
                (rest.uah(), self.balance_at),
            )?
        } else {
            Amount::ZERO
        };
        let other_debtors =
            Valued::at(CurAmount::new(other_debtors, total.currency()), &self.i.fx)?;
        Ok(MoneySplit {
            covered,
            other_debtors,
            rest: rest.checked_sub(other_debtors)?,
        })
    }

    /// The accounts of the party. The debt account is 362 / 632 for a nonresident, also under a
    /// hryvnia contract; the currency of the contract (`foreign`) still decides the currency.
    fn accounts(&self) -> Result<PartyAccounts> {
        let Input { ctx, doc, .. } = *self.i;
        let accounts = SettlementAccounts::for_org(ctx, &doc.org, doc.date)?;
        let foreign_party = settlements::foreign_accounts(ctx, &self.party.id())?;
        Ok(PartyAccounts {
            debt: accounts.debt(self.side, foreign_party).to_string(),
            advance: accounts.advance(self.side).to_string(),
        })
    }

    /// The legs of the money: the covered part, the debt on 377 and the rest, each on its account;
    /// or the one leg on the account the accountant chose.
    fn push_legs(
        &self,
        accounts: &PartyAccounts,
        split: &MoneySplit,
        plan: &mut Plan,
    ) -> Result<()> {
        let (covered_item, rest_item) = self.cash_flow_items()?;
        if let Some(c) = self.chosen {
            plan.leg(
                &c.account,
                c.subs.clone(),
                self.i.total,
                c.cash_flow,
                &c.text,
            );
            return Ok(());
        }

        let subs = vec![self.party.to_string(), self.contract.to_string()];
        let (covered_text, rest_text) = self.leg_texts();
        // A payment closes the debt and leaves an advance; a refund returns the advance and leaves
        // a debt.
        let (covered_account, rest_account) = if self.op.is_refund() {
            (&accounts.advance, &accounts.debt)
        } else {
            (&accounts.debt, &accounts.advance)
        };
        if !split.covered.is_zero() {
            plan.leg(
                covered_account,
                subs.clone(),
                split.covered,
                covered_item,
                covered_text,
            );
        }
        if !split.other_debtors.is_zero() {
            plan.leg(
                OTHER_DEBTORS,
                subs.clone(),
                split.other_debtors,
                covered_item,
                "Оплата від покупця (розрахунки з іншими дебіторами)",
            );
        }
        if !split.rest.is_zero() {
            plan.leg(rest_account, subs, split.rest, rest_item, rest_text);
        }
        Ok(())
    }

    /// The cash-flow items of the covered part and of the rest. Each part has its own item; for a
    /// contract of investing or financing activity, that activity classifies both parts.
    fn cash_flow_items(&self) -> Result<(Option<Id>, Option<Id>)> {
        let Input { ctx, doc, .. } = *self.i;
        let op = self.op;
        let (covered, rest) = match contract_cash_flow(op, contract_activity(ctx, self.contract)?) {
            Some(code) => (code, code),
            None if op.is_refund() => (op.cash_flow(), op.cash_flow()),
            None => (op.cash_flow(), op.advance_cash_flow()),
        };
        Ok((cash_flow(ctx, doc, covered)?, cash_flow(ctx, doc, rest)?))
    }

    /// The texts of the entries of the covered part and of the rest.
    fn leg_texts(&self) -> (&'static str, &'static str) {
        match (self.side, self.op.is_refund()) {
            (Side::Customer, false) => ("Оплата від покупця", "Аванс від покупця"),
            (Side::Supplier, false) => ("Оплата постачальнику", "Аванс постачальнику"),
            (Side::Customer, true) => ("Повернення авансу покупцю", "Повернення коштів покупцю"),
            (Side::Supplier, true) => (
                "Повернення авансу постачальником",
                "Повернення коштів постачальником",
            ),
        }
    }

    /// The VAT of the money: by the rates of the goods it pays for, otherwise at the rate of the
    /// document.
    fn vat(&self, balance: &OpenBalance, split: &MoneySplit) -> Result<MoneyVat> {
        let Input {
            ctx, doc, total, ..
        } = *self.i;
        // temporary: what the money is worth for the first event of the contract; for a refund of a
        // currency advance to a buyer it is the historical hryvnias of the advance, not the
        // currency at the rate of the refund
        let (base, covered_base) = if self.is_customer_refund() && self.i.foreign {
            self.refund_value(balance, split)?
        } else {
            (total.uah(), split.covered.uah())
        };
        let rate = vat_fields(&self.vat_rates, doc)?;
        let goods = if PaymentRate::taxed_in(doc)? {
            PaidGoods::of(ctx, doc, self.op, self.party, Some(self.contract))?
        } else {
            None
        };

        let amount = match (&goods, rate) {
            (Some(goods), _) => goods.booked_vat(base),
            (None, Some((rate, _))) => GrossAmount::from_amount(base)
                .split_vat(rate, kernel::Rounding::Kopeck)
                .vat(),
            (None, None) => Amount::ZERO,
        };
        // One rule of the core for the first event of every document (tr-c-01).
        let direction = payment::payment_direction(
            ctx,
            &doc.org,
            doc.date,
            self.side,
            self.party,
            self.contract,
        )?;
        Ok(MoneyVat {
            base,
            covered_base,
            rate,
            goods,
            amount,
            direction,
        })
    }

    /// What a refund of a currency advance to a buyer is worth for the first event of the contract
    /// (temporary): the refunded advance at its historical hryvnias, not the currency at the rate
    /// of the refund. That means the advance on 681 at the rate of its receipt
    /// (`advance_offset_in`, П(С)БО 21 п. 6) and the overpayment demanded back on 685 at the value
    /// it came there with (`demanded_overpayment_historical`). The advance received is the first
    /// event, so its liabilities are fixed in hryvnias on the date of the money (п. 187.1 «а»,
    /// 188.1 ПКУ). The refund decreases that very part of them (п. 192.1 ПКУ), so a full refund
    /// brings the tax invoice to zero (Порядок № 1307 п. 23; ЗІР 101.15 № 43216). The part above
    /// the advance (money for returned goods, a debt of the seller) is taken at the rate of the
    /// refund. Returns the whole value and the value of the covered (advance) part.
    fn refund_value(&self, balance: &OpenBalance, split: &MoneySplit) -> Result<(Amount, Amount)> {
        let Input {
            ctx, doc, total, ..
        } = *self.i;
        let currency = holder_currency(self.i)?;
        if let Some(c) = self.chosen
            && !c.party.in_register
        {
            // The overpayment demanded back on 685; another account outside the register keeps no
            // advance, so the money is at its rate.
            let historical = fx_settlement::demanded_overpayment_historical(
                ctx,
                &doc.org,
                self.party,
                self.contract,
                currency,
                self.balance_at,
                total.cur(),
            )?;
            return Ok(match historical {
                Some(value) => (value, Amount::ZERO),
                None => (total.uah(), Amount::ZERO),
            });
        }

        let covered = settlements::advance_offset_in(balance.parts, split.covered.cur())?.uah();
        Ok((covered + split.rest.uah(), covered))
    }

    /// The advance received is the first event (п. 187.1 ПКУ): its VAT is the liability of the
    /// payment, Дт 643 Кт 641, which the shipment that offsets the advance closes later
    /// (`module_sdk_ledger::vat::liability`). The part that closes a debt bears none (the shipment
    /// booked it). Goods at a commission agent have booked theirs too, though no debt shows them
    /// before the report: only the money above them is a new first event.
    fn advance_liability(
        &self,
        balance: &OpenBalance,
        split: &MoneySplit,
        vat: &MoneyVat,
    ) -> Result<Option<GlEntry>> {
        let Input {
            ctx, doc, total, ..
        } = *self.i;
        let advance = split.rest.uah();
        if self.op != Op::CustomerPayment
            || !advance.is_positive()
            || vat.amount.is_zero()
            || vat.direction.is_none()
        {
            return Ok(None);
        }

        let above_supplies = liability::first_event_of_payment(
            ctx,
            &doc.org,
            (&self.party.id(), &self.contract.id(), balance.deal),
            MomentBound::Before(doc.moment()),
            vat.base,
        )?;
        let first_event = match above_supplies {
            Some(new) => new.min_of(advance),
            // No supply ahead of its revenue: the whole advance is a first event.
            None => advance,
        };
        if !first_event.is_positive() {
            return Ok(None);
        }

        Ok(liability::advance(
            // «ПДВ авансу»
            balance_kind::subs(
                self.party.id(),
                self.contract.id(),
                &balance_kind::kind_id(ctx, Kind643::Advance)?,
            ),
            self.advance_vat(vat, first_event, total.uah())?,
            liability::vat_tax_id(ctx)?.as_deref(),
            format!(
                "Податкові зобов'язання з ПДВ з одержаного авансу, {}",
                doc.number
            ),
        ))
    }

    /// A refund of an advance received moves the VAT of the refunded advance from «ПДВ авансу» to
    /// «зменшення, що чекає реєстрації РК» on the date of the refund, because the liabilities
    /// decrease only when the adjustment is registered (пп. 192.1.1 ПКУ, останній абзац).
    fn refunded_advance_vat(
        &self,
        balance: &OpenBalance,
        vat: &MoneyVat,
    ) -> Result<Option<GlEntry>> {
        let Input {
            ctx, doc, total, ..
        } = *self.i;
        if !self.is_customer_refund() || vat.direction.is_none() || !total.uah().is_positive() {
            return Ok(None);
        }
        let (party, contract) = (self.party.to_string(), self.contract.to_string());
        let held = balance_kind::kind_balance(
            ctx,
            &doc.org,
            &party,
            &contract,
            Kind643::Advance,
            MomentBound::Before(doc.moment()),
        )?;
        let part = self.refunded_part_of(held, balance, vat)?;
        if !part.is_positive() {
            return Ok(None);
        }

        balance_kind::transition(
            ctx,
            [Some(party), Some(contract)],
            Kind643::Advance,
            Kind643::PendingAdjustment,
            part,
            format!(
                "ПДВ повернутого авансу чекає реєстрації розрахунку коригування (пп. 192.1.1 ПКУ), {}",
                doc.number
            ),
        )
    }

    /// The part of `held`, the VAT of the advances received, that the refund returns.
    ///
    /// The VAT of the refunded part is computed like that of the advance (at the rate of the
    /// refunded advance, so the adjustment on it agrees to the kopeck); when the whole advance goes
    /// back, it is the whole balance of the kind. It is never more than the kind holds (if the
    /// payer status or the contract gave the advance no VAT, nothing moves). Only the part that the
    /// first event loses moves (`liability::refund_decrease`): money for returned goods that is the
    /// seller's debt goes back first and is no advance, since its VAT became «зменшення» with the
    /// return (Дт 643 Кт 704).
    fn refunded_part_of(
        &self,
        held: Amount,
        balance: &OpenBalance,
        vat: &MoneyVat,
    ) -> Result<Amount> {
        if !held.is_positive() {
            return Ok(Amount::ZERO);
        }
        let (decrease, whole) = liability::refund_decrease(
            self.i.ctx,
            &self.i.doc.org,
            (&self.party.id(), &self.contract.id(), balance.deal),
            MomentBound::Before(self.i.doc.moment()),
            vat.base,
        )?;
        if !decrease.is_positive() {
            return Ok(Amount::ZERO);
        }
        if whole {
            return Ok(held);
        }

        let by_rate = self.advance_vat(vat, decrease, vat.base)?;
        let part = if by_rate.is_positive() {
            by_rate
        } else {
            liability::share(held, decrease, vat.base)
        };
        Ok(part.min_of(held))
    }

    /// The VAT of the advance part `part` of a payment `total` (for a refund, the part above the
    /// advance). Money paid for the lines of [`PaidGoods`] (the goods of an invoice for payment, a
    /// sale or a receipt of the counterparty, «на підставі» or named by the payment; the advance a
    /// refund gives back) takes their VAT, by their rates (п. 193.1 ПКУ; the tax invoice on the
    /// advance takes the same rows, Порядок № 1307 п. 16). Otherwise the rate of the payment
    /// applies.
    fn advance_vat(&self, vat: &MoneyVat, part: Amount, total: Amount) -> Result<Amount> {
        Ok(match &vat.goods {
            Some(_) if part >= total => vat.amount,
            Some(goods) if part.is_positive() => goods.advance_vat(total, part).min_of(vat.amount),
            Some(_) => Amount::ZERO,
            None => liability::advance_part_vat(
                &self.vat_rates,
                vat.amount,
                part,
                total,
                PaymentRate::doc_code(self.i.doc)?,
            ),
        })
    }

    /// The VAT the money moves in the settlements of its contract. The part that settles the open
    /// balance takes out the VAT inside that balance in proportion to the part settled
    /// (`module_sdk_ledger::settlements::Balance::vat_share`). Only the rest, a new advance (or a
    /// new debt of a refund), bears the VAT at the rate of the document (ПКУ п. 193.1; for a
    /// customer the same VAT as its liability on 643). So a settled contract keeps no VAT: the VAT
    /// inside a debt does not outlive the debt (an exempt supply, a supplier that was not a VAT
    /// payer, another rate, a
    /// `debtVat` entered by hand). The first event of the payment in `vat_events` stays the whole
    /// payment at the rate of the document, because that is the fact of the payment for п. 187.1,
    /// 198.2 ПКУ.
    fn settled_vat(
        &self,
        balance: &OpenBalance,
        split: &MoneySplit,
        vat: &MoneyVat,
    ) -> Result<Amount> {
        let covered = match &balance.settles {
            // A payment settles the debt (a positive balance), a refund the advance (a negative one).
            Settles::Contract { uah, vat: inside } => {
                let open = settlements::Balance::uah(*uah).with_vat(*inside);
                if self.op.is_refund() {
                    open.advance_vat_share(vat.covered_base)
                } else {
                    open.debt_vat_share(vat.covered_base)
                }
            }
            Settles::Deals(balances) => {
                balances.settled_vat(balance.deal, self.op.is_refund(), split.covered.cur())
            }
        };
        let rest = self.advance_vat(vat, split.rest.uah(), vat.base)?;
        Ok(covered + rest)
    }

    /// The movement of the `settlements` register, with the VAT `settled` that leaves (or enters)
    /// the settlements and the VAT `first_event` of the whole payment that it reports. The part
    /// closed on 377 is outside the register, so a payment that closes only 377 moves nothing there
    /// (its first event is still the whole payment in `vat_events`).
    fn register_movement(
        &self,
        split: &MoneySplit,
        settled: Amount,
        first_event: Amount,
    ) -> Result<Option<RegMovement>> {
        let (sign, moved) = match self.chosen {
            Some(c) => match &c.register {
                Some(m) => (m.sign, self.moved_by_chosen(m)?),
                None => return Ok(None),
            },
            None => {
                let sign = if self.op.is_refund() { 1 } else { -1 };
                (sign, self.i.total.checked_sub(split.other_debtors)?)
            }
        };
        if self.chosen.is_none() && moved.is_zero() {
            return Ok(None);
        }

        let movement = settlements::settling_movement_valued(
            self.side,
            self.party,
            self.contract,
            sign,
            moved,
            settled,
            first_event,
        );
        // The money settles the currency debt (or refunds the advance) at the rate of its date: the
        // difference is the calculator's `fx_settlement`.
        Ok(Some(if self.chosen.is_none() && self.i.foreign {
            DebtValue::Rate.stamp(movement)
        } else {
            movement
        }))
    }

    /// The amounts of the movement that the chosen account makes in the register. They are in the
    /// currency of the contract, read strictly like the balance of the settlement, so the payment
    /// reads the currency of the contract in one way.
    fn moved_by_chosen(&self, movement: &RegMovement) -> Result<Valued> {
        let currency = module_sdk_ledger::fx::contract_currency_strict(self.i.ctx, self.contract)?;
        Valued::new(
            CurAmount::new(movement_amount(movement, "curAmount"), currency),
            movement_amount(movement, "amount"),
        )
        .ok_or_else(|| Error::internal("рух розрахунків за гривневим договором: дві різні суми"))
    }

    /// The debt and the advance of the money, as the form shows them.
    fn debt_and_advance(&self, split: &MoneySplit) -> Result<(Valued, Valued)> {
        if self.op.is_refund() {
            return Ok((split.rest, split.covered));
        }
        Ok((split.covered.checked_add(split.other_debtors)?, split.rest))
    }

    /// The exchange difference of the settled part on the date of the operation (П(С)БО 21 п. 8),
    /// which the form shows before posting. A posting books none, because the calculator
    /// `fx_settlement` does; «Інша операція» has none either, because the accountant chose the
    /// account.
    fn fx_difference(
        &self,
        balance: &OpenBalance,
        split: &MoneySplit,
        advance_account: &str,
    ) -> Result<Option<FxDifference>> {
        let Input { ctx, doc, .. } = *self.i;
        if self.chosen.is_some() || !self.i.preview || !self.i.foreign {
            return Ok(None);
        }
        if self.op.is_refund() {
            // The advance at its historical value, taken from the advance account, not from the
            // contract balance of the register (see `advance_book_value`).
            let advance_uah = match self.fx_at {
                Some(at) => {
                    fx_settlement::advance_book_value(ctx, &doc.org, doc.date, self.key(), at)?
                }
                None => match &balance.settles {
                    Settles::Contract { uah, .. } => -*uah,
                    Settles::Deals(balances) => balances.reached_advance(balance.deal).0,
                },
            };
            return fx_settlement::advance_refund_difference(
                self.side,
                advance_account,
                advance_uah,
                balance.covers,
                split.covered,
            );
        }

        let Some(at) = self.fx_at else {
            return Ok(None);
        };
        fx_settlement::difference(ctx, &doc.org, doc.date, at, self.key(), split.covered)
    }

    /// A customer payment at the rate «Звільнено від ПДВ» is the first event of the exempt supply:
    /// it writes the event of the rate without VAT (so the tax invoice «Без ПДВ» and lines 5, 5.1
    /// of the return follow the advance).
    fn exempt_event(&self, vat: &MoneyVat) -> Result<Option<RegMovement>> {
        let Input { ctx, doc, .. } = *self.i;
        if vat.rate.is_some() || !exempt_advance::first_event(ctx, doc, self.op)? {
            return Ok(None);
        }
        let exempt = PaymentVatRate::Exempt.code();
        let event = VatEvent::new(module_sdk_ledger::vat::OUT, "PAYMENT")
            .party(self.party.id(), self.contract.id())
            .sign(self.event_sign())
            .amounts(vat.base, Amount::ZERO)
            .rate_bp(0)
            .attrs(rate_attrs(exempt)?);
        Ok(Some(event.movement()))
    }

    /// The first events of the money in `vat_events`.
    ///
    /// п. 187.1 ПКУ: a customer payment is the first event for the liabilities, and a payment to a
    /// VAT-paying supplier is the first event for the tax credit (п. 198.2 ПКУ). The refund of such
    /// a payment lowers the payments of the contract: it is the same event as an expense
    /// (`sign = −1`). mod-vat recomputes the first-event cover and issues the decreasing adjustment
    /// for the part that shipments do not cover (п. 192.1 ПКУ), or waits for the supplier's one in
    /// «Контроль ПДВ». The direction comes from
    /// `module_sdk_ledger::vat::payment::payment_direction` (the supplier's status on the date of
    /// the payment). A payment the accountant marks «Не є об'єктом», or a payment to a supplier
    /// marked «Звільнено», writes no event; the exempt advance of a customer is
    /// [`Settling::exempt_event`]. The rule
    /// `engine.contract_payments_have_vat_events` reads the same rate of the document.
    fn first_events(&self, vat: &MoneyVat) -> Result<Vec<RegMovement>> {
        let (Some((_, code)), Some(direction)) = (vat.rate, vat.direction) else {
            return Ok(Vec::new());
        };
        let event = VatEvent::new(direction, "PAYMENT")
            .party(self.party.id(), self.contract.id())
            .sign(self.event_sign());
        let Some(goods) = &vat.goods else {
            // The code of a zero rate goes with the event (`VatEvent::rate`).
            let whole = event
                .amounts(vat.base, vat.amount)
                .rate(&self.vat_rates, code);
            return Ok(vec![whole.movement()]);
        };

        // One event per rate of the goods paid for (as a shipment writes one per rate): the first
        // event of the payment is the payment of these goods (п. 187.1 «а», 193.1 ПКУ).
        let mut events = Vec::new();
        for part in goods.first_event_parts(vat.base) {
            if part.gross.is_zero() {
                continue;
            }
            let mut of_rate = event
                .clone()
                .amounts(part.gross, part.vat)
                .rate(&self.vat_rates, &part.rate);
            if !module_sdk_ledger::vat::is_taxed(&part.rate) {
                of_rate = of_rate.attrs(rate_attrs(&part.rate)?);
            }
            events.push(of_rate.movement());
        }
        Ok(events)
    }

    /// A payment adds to the payments of the contract, its refund lowers them.
    fn event_sign(&self) -> i8 {
        if self.op.is_refund() { -1 } else { 1 }
    }
}

/// The currency of the money holder.
fn holder_currency(i: &Input<'_>) -> Result<Currency> {
    Currency::parse(&i.holder.currency).map_err(|e| {
        Error::internal(format!(
            "валюта рахунку (каси) «{}»: {e}",
            i.holder.currency
        ))
    })
}

/// A refund of the overpayment that the buyer demanded back. The money settles the credit of 685
/// under the contract (the account the demand moved the overpayment to), as «Інше списання» on that
/// account would. The calculator `fx_settlement` books the exchange difference of the settled part
/// on the date of the refund (НП(С)БО 21 п. 8), since the `cash` movement declares that the money
/// settles the item at the rate of its date. A refund above the demanded overpayment is rejected:
/// the rest is an advance, refunded by a separate document.
fn demanded_refund(
    i: &Input<'_>,
    settlements: SettlementBalance<'_>,
    fx_at: Option<MomentBound>,
    plan: &mut Plan,
    (party, contract): (Ref<Counterparty>, Ref<Contract>),
    owed: Valued,
) -> Result<()> {
    let (ctx, doc, total) = (i.ctx, i.doc, i.total);
    let owed_cur = owed.cur();
    if total.cur().amount() > owed_cur.amount() {
        return Err(Error::validation(format!(
            "Сума повернення {} {cur} більша за переплату, яку за договором вимагають повернути грошима ({} {cur}): решту поверніть окремим документом",
            module_sdk_ledger::format::amount(total.cur().amount()),
            module_sdk_ledger::format::amount(owed_cur.amount()),
            cur = owed_cur.currency().as_str(),
        )));
    }
    let account = module_sdk_ledger::acc::OTHER_CREDITORS.code();
    let chosen = Chosen {
        op: Op::CustomerRefund,
        party: ContractSide {
            side: Side::Customer,
            counterparty: party.id(),
            contract: contract.id(),
            in_register: false,
        },
        account: account.to_string(),
        subs: vec![party.to_string(), contract.to_string()],
        cash_flow: cash_flow(ctx, doc, Op::CustomerRefund.cash_flow())?,
        text: "Повернення переплати покупцю".to_string(),
        register: None,
    };
    payment(i, settlements, fx_at, plan, Some(&chosen))?;
    plan.settles = Some(DebtValue::Rate);
    // The money returns the overpayment, no new debt of the buyer.
    plan.advance = total;
    plan.debt = Valued::zero(total.currency());
    Ok(())
}

/// The attributes of a payment event of a rate without VAT: the rate code (`attrs.vatRate`, because
/// the rate in basis points says nothing about it).
fn rate_attrs(code: &str) -> Result<module_sdk_ledger::vat::attrs::VatEventAttrs> {
    Ok(attrs::VatEventAttrs {
        vat_rate: VatEventAttrs::rate_of(code)?,
        ..Default::default()
    })
}
