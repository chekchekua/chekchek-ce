//! Buyers' money that a payment agent (or a delivery service) received for the seller: the buyers'
//! settlements against the claim on the agent.

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::{GrossAmount, MomentBound, Valued};
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{
    Balance, SettlementAccounts, SettlementMove, Side, balance, foreign_accounts,
};
use module_sdk_ledger::typed::{Account, Ref};
use module_sdk_ledger::vat::balance_kind::{kind_id, subs};
use module_sdk_ledger::vat::payment::{BuyerMoney, PaidVat, PaymentQuery, buyer_money, resolve};
use module_sdk_ledger::vat::{Kind643, OUT, VatEvent, VatRate, VatRates, liability};

/// What a buyer paid to an agent of the seller, as [`post_held`] books it.
pub(crate) struct HeldPayment {
    pub deal: Deal,
    pub amount: Amount,
    pub content: String,
}

/// A contract of a buyer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Deal {
    pub counterparty: Ref<Counterparty>,
    pub contract: Ref<Contract>,
}

/// The account of the claim on the agent, with the agent and the contract with it.
pub(crate) struct AgentClaim<'a> {
    pub account: &'a str,
    pub subs: [Option<String>; 3],
}

/// The debt of a contract that the same document accrued before the payment (the revenue of the
/// parcels a delivery service handed over).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Accrued {
    pub debt: Amount,
    pub vat: Amount,
}

/// What the document knows of a contract while its rows settle the debt one after another.
struct DealState {
    /// The settlements before the document.
    stored: Balance,
    accrued: Accrued,
    /// The VAT in the money of the contract, by the same core function that the bank, the cash desk
    /// and the agent use ([`resolve`]: the contract's regime, the debt at its rates, the debt that
    /// the first event never saw, and the rest as an advance at the basic rate).
    vat: Option<PaidVat>,
    /// How much of the debt the earlier rows have settled.
    settled: Amount,
}

/// A payment split by what it settles.
struct Split {
    /// The part of the debt that this payment settles: from `from` to `to` of it.
    from: Amount,
    to: Amount,
    /// The advance above the debt.
    advance: Amount,
}

/// The VAT inside a payment.
struct SplitVat {
    total: Amount,
    advance: Amount,
}

/// Posts the payments `rows`: the buyer's settlement (Ct 361 up to the debt, the rest Ct 681)
/// against the claim on the agent, the `settlements` movement and the `AGENT_HELD` event of
/// `vat_events` (not a first event, `module_sdk_ledger::vat::cover::Cover::hold`). The rows of one
/// buyer's contract settle its debt one after another.
///
/// `accrued` holds the debts that the same document accrued before. `receipt` means that the payment
/// was confirmed by a fiscal receipt on its day (п. 187.5 ПКУ): it writes the event `PAYMENT`, the
/// first event, with the VAT of the advance part on Дт 643 Кт 641, instead of `AGENT_HELD`.
pub(crate) fn post_held(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    agent: &AgentClaim<'_>,
    rows: &[HeldPayment],
    accrued: &BTreeMap<Deal, Accrued>,
    receipt: bool,
    set: &mut MovementSet,
) -> Result<()> {
    let chart = ctx.chart()?;
    let rates = VatRates::on(ctx, doc.date)?;
    let posting = Held {
        ctx,
        doc,
        agent,
        agent_account: Account::parse(agent.account, &chart)?,
        accounts: SettlementAccounts::for_org(ctx, &doc.org, doc.date)?,
        chart,
        standard: rates.standard()?,
        rates,
        receipt,
    };
    let mut deals: BTreeMap<Deal, DealState> = BTreeMap::new();
    for row in rows.iter().filter(|row| row.amount.is_positive()) {
        let state = match deals.remove(&row.deal) {
            Some(state) => state,
            None => {
                // saturate: a contract the document accrued nothing on adds nothing
                let accrued = accrued.get(&row.deal).copied().unwrap_or_default();
                posting.read_deal(row.deal, accrued)?
            }
        };

        let split = state.split(row.amount);
        let vat = posting.vat_of(&state, &split);
        posting.settle(row, &split, set)?;
        set.movement(
            SettlementMove::new(
                Side::Customer,
                row.deal.counterparty.id(),
                row.deal.contract.id(),
            )
            .sign(-1)
            .valued(Valued::in_uah(row.amount))
            .vat(vat.total)
            .movement(),
        );
        posting.vat_event(row, &vat, set)?;

        deals.insert(
            row.deal,
            DealState {
                settled: split.to,
                ..state
            },
        );
    }
    Ok(())
}

impl DealState {
    /// The debt that the payments settle: the stored one and the one this document accrued.
    fn debt(&self) -> Amount {
        self.stored_debt() + self.accrued.debt
    }

    fn stored_debt(&self) -> Amount {
        let (debt, _) = self.stored.ledger_split_uah();
        debt
    }

    fn split(&self, amount: Amount) -> Split {
        let covered = (self.debt() - self.settled)
            .max_of(Amount::ZERO)
            .min_of(amount);
        Split {
            from: self.settled,
            to: self.settled + covered,
            advance: amount - covered,
        }
    }
}

impl Split {
    fn covered(&self) -> Amount {
        self.to - self.from
    }
}

/// The posting of the payments of one document.
struct Held<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    agent: &'a AgentClaim<'a>,
    agent_account: Account,
    accounts: SettlementAccounts,
    chart: Chart,
    rates: VatRates,
    /// The basic rate on the date of the document.
    standard: VatRate,
    /// Whether the payment was confirmed by a fiscal receipt on its day.
    receipt: bool,
}

impl Held<'_, '_> {
    fn read_deal(&self, deal: Deal, accrued: Accrued) -> Result<DealState> {
        let query = PaymentQuery {
            payment: self.doc,
            side: Side::Customer,
            counterparty: deal.counterparty.id(),
            contract: Some(deal.contract.id()),
            refund: false,
            before: MomentBound::Before(self.doc.moment()),
            rate: self.standard.code(),
            foreign_holder: false,
        };
        Ok(DealState {
            stored: balance(self.ctx, deal.counterparty, deal.contract, Side::Customer)?,
            accrued,
            vat: resolve(self.ctx, &query)?,
            settled: Amount::ZERO,
        })
    }

    /// The buyer's settlement: the debt first, the rest is an advance.
    fn settle(&self, row: &HeldPayment, split: &Split, set: &mut MovementSet) -> Result<()> {
        let Deal {
            counterparty,
            contract,
        } = row.deal;
        let party = foreign_accounts(self.ctx, &counterparty.id())?;
        for (amount, credit, what) in [
            (
                split.covered(),
                self.accounts.debt(Side::Customer, party),
                "Оплата покупця через платіжного агента",
            ),
            (
                split.advance,
                self.accounts.advance(Side::Customer),
                "Аванс покупця через платіжного агента",
            ),
        ] {
            if amount.is_zero() {
                continue;
            }
            let mut entry = GlEntry::between(
                self.agent_account.clone(),
                Account::parse(credit, &self.chart)?,
                amount,
            )
            .content(format!("{what}, {}", row.content));
            entry.dr_sub = self.agent.subs.clone();
            entry.cr_sub = [
                Some(counterparty.to_string()),
                Some(contract.to_string()),
                None,
            ];
            set.entry(entry);
        }
        Ok(())
    }

    /// The VAT inside a payment, in this order: first the debt that the settlements held before the
    /// document, then the debt this document accrued (with its own VAT), then the advance. A row's
    /// slice is the difference between the VAT of the amounts paid before and after the row, so the
    /// rows of one contract split the debt's VAT without a remainder.
    fn vat_of(&self, deal: &DealState, split: &Split) -> SplitVat {
        let held = deal.stored_debt().max_of(Amount::ZERO);
        // The debt the settlements held before the document: the VAT inside it is settled the way
        // the bank and the cash desk settle it (`posting/settlement.rs`,
        // `Balance::debt_vat_share`), regardless of the money's regime (a service supplied with VAT
        // under an export contract, a debt from the time the organization was a VAT payer, a debt
        // without VAT events).
        let stored =
            Balance::of_register(deal.stored.amount, deal.stored.cur).with_vat(deal.stored.vat);
        let stored_vat = stored.debt_vat_share(split.to.min_of(held))
            - stored.debt_vat_share(split.from.min_of(held));

        let own = (split.to.min_of(deal.debt()) - split.from.max_of(held)).max_of(Amount::ZERO);
        let own_vat = Balance::uah(deal.accrued.debt)
            .with_vat(deal.accrued.vat)
            .debt_vat_share(own);

        // The advance above the debt, by `resolve` (the regime of the contract: no VAT in the money
        // of a contract «без ПДВ», an export one, a non-payer).
        let in_money = |amount: Amount| match &deal.vat {
            Some(paid) => paid.vat(amount),
            // With no answer, the payment takes the basic rate of its date.
            None => self.in_gross(amount),
        };
        let advance = in_money(held + split.advance) - in_money(held);

        SplitVat {
            total: stored_vat + own_vat + advance,
            advance,
        }
    }

    /// The VAT inside a sum at the basic rate.
    fn in_gross(&self, sum: Amount) -> Amount {
        self.rates
            .in_gross(self.standard, GrossAmount::from_amount(sum))
            .vat()
    }

    /// The event of a payment for VAT.
    ///
    /// Under п. 187.5 ПКУ the fiscal receipt on the day of the payment makes it the first event: the
    /// advance part bears its VAT (Дт 643 Кт 641), and the part that settles a debt bears none (the
    /// shipment booked it). Otherwise (п. 187.1 «а» ПКУ) the money at the agent is not a first event
    /// yet and is held in the cover. The money for an exempt supply goes the same way, without VAT.
    fn vat_event(&self, row: &HeldPayment, vat: &SplitVat, set: &mut MovementSet) -> Result<()> {
        let Deal {
            counterparty,
            contract,
        } = row.deal;
        let (org, date) = (&self.doc.org, self.doc.date);
        let Some(money) = buyer_money(self.ctx, org, date, counterparty, contract)? else {
            return Ok(());
        };

        if self.receipt {
            // рядок 1 of the declaration: «ПДВ авансу»
            let kind = kind_id(self.ctx, Kind643::Advance)?;
            let liability = liability::advance(
                subs(counterparty, contract, &kind),
                vat.advance,
                liability::vat_tax_id(self.ctx)?.as_deref(),
                format!(
                    "Податкові зобов'язання з ПДВ з авансу, оплаченого через платіжного агента з фіскальним чеком (п. 187.5 ПКУ), {}",
                    row.content
                ),
            );
            if let Some(entry) = liability {
                set.entry(entry);
            }
        }
        let event = if self.receipt {
            "PAYMENT"
        } else {
            "AGENT_HELD"
        };
        let of_deal = VatEvent::new(OUT, event).party(counterparty.id(), contract.id());
        set.movement(
            match money {
                BuyerMoney::Taxed => of_deal
                    .amounts(row.amount, self.in_gross(row.amount))
                    .rate(&self.rates, self.standard.code()),
                BuyerMoney::Exempt => of_deal
                    .amounts(row.amount, Amount::ZERO)
                    .rate(&self.rates, VatRate::Exempt.code()),
            }
            .movement(),
        );
        Ok(())
    }
}
