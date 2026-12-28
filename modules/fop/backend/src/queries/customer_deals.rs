//! The settlements of a contract with a buyer as the events of [`crate::domain::buyer_money`],
//! with the cost of the goods of every sale: what the calculator of the goods needs to know when
//! the cost of a sale is paid for by its buyer.

use std::collections::HashSet;

use module_sdk_ledger::cash::{MoneyNature, NatureRecord};
use module_sdk_ledger::core_docs::opening_contributor::OPENING_BALANCE;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{SettlementRecord, Side};
use module_sdk_ledger::typed::{Ref, RegisterRecord};

use crate::domain::buyer_money::Event;
use crate::model::status::Timeline;
use crate::queries::goods_movements::Goods;

/// A contract with a buyer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BuyerKey {
    pub buyer: Ref<Counterparty>,
    pub contract: Ref<Contract>,
}

/// The net change of the settlements by one document at one moment.
pub struct Change {
    pub at: StoredMovement,
    /// In the currency of the contract: more owed by the buyer is positive.
    cur: CurAmount,
}

/// The settlements of a contract with a buyer.
pub struct BuyerDeal {
    pub changes: Vec<Change>,
    pub events: Vec<Event>,
}

impl BuyerDeal {
    pub fn load(
        ctx: &ReadCtx<'_>,
        org: &Id,
        timeline: &Timeline,
        key: BuyerKey,
        goods: &mut Goods<'_, '_>,
    ) -> Result<Self> {
        let changes = changes(ctx, org, key)?;
        let returns = ctx.app().documents_with(Cap::SupplyReturn(Side::Customer));
        let mut events = Vec::with_capacity(changes.len());
        for change in &changes {
            events.push(event(
                ctx,
                timeline,
                key,
                change,
                (&changes, &returns, &mut *goods),
            )?);
        }
        Ok(BuyerDeal { changes, events })
    }

    /// The index of the sale made by the document.
    pub fn sale(&self, recorder: &Id) -> Option<usize> {
        sale_among(&self.changes, recorder)
    }
}

fn sale_among(changes: &[Change], recorder: &Id) -> Option<usize> {
    changes
        .iter()
        .position(|c| c.at.recorder_id == *recorder && c.cur.is_positive())
}

/// The contract with a buyer of a key of `settlements`.
pub fn buyer_deal(key: &DimKey) -> Result<Option<BuyerKey>> {
    deal_key(key.dim(0), key.dim(1), key.dim(2))
}

fn deal_key(
    buyer: Option<&str>,
    contract: Option<&str>,
    side: Option<&str>,
) -> Result<Option<BuyerKey>> {
    let (Some(buyer), Some(contract), Some(Side::Customer)) = (
        module_sdk_ledger::stored_id(buyer, "вимір «Контрагент» регістра")?,
        module_sdk_ledger::stored_id(contract, "вимір «Договір» регістра")?,
        side.and_then(Side::parse),
    ) else {
        return Ok(None);
    };
    Ok(Some(BuyerKey {
        buyer: Ref::new(buyer),
        contract: Ref::new(contract),
    }))
}

/// The contract whose buyer owes for the sale the document made: `None` when the document left no
/// debt (a retail sale) or is no sale.
pub fn sale_deal_of(ctx: &ReadCtx<'_>, recorder: &Id) -> Result<Option<BuyerKey>> {
    let own: Vec<(StoredMovement, SettlementRecord)> = settled_by(ctx, recorder)?;
    for (m, _) in &own {
        let Some(key) = buyer_key_of(m)? else {
            continue;
        };
        let of_key: Vec<_> = own
            .iter()
            .filter(|(_, r)| r.counterparty == Some(key.buyer) && r.contract == Some(key.contract))
            .cloned()
            .collect();
        if net(of_key)?.iter().any(|c| c.cur.is_positive()) {
            return Ok(Some(key));
        }
    }
    Ok(None)
}

/// The settlements with buyers a document moved.
fn settled_by(ctx: &ReadCtx<'_>, recorder: &Id) -> Result<Vec<(StoredMovement, SettlementRecord)>> {
    let currencies = ctx.currencies();
    let mut out = Vec::new();
    for m in ctx.recorder_movements(recorder)? {
        if m.register == SettlementRecord::CODE {
            let r = SettlementRecord::from_movement_in(&m, &currencies)?;
            if r.side == Side::Customer {
                out.push((m, r));
            }
        }
    }
    Ok(out)
}

/// The contract with a buyer of a movement of `settlements`.
pub(crate) fn buyer_key_of(m: &StoredMovement) -> Result<Option<BuyerKey>> {
    let f = SettlementRecord::F;
    deal_key(
        m.row.dim(f.counterparty.name()),
        m.row.dim(f.contract.name()),
        m.row.dim(f.side.name()),
    )
}

/// The contracts with buyers that the document settles.
pub fn buyer_deals_of(ctx: &ReadCtx<'_>, recorder: &Id) -> Result<Vec<BuyerKey>> {
    let mut out = Vec::new();
    for (m, _) in settled_by(ctx, recorder)? {
        out.extend(buyer_key_of(&m)?);
    }
    let mut seen = HashSet::new();
    out.retain(|k| seen.insert(*k));
    Ok(out)
}

/// The changes in time order.
fn changes(ctx: &ReadCtx<'_>, org: &Id, key: BuyerKey) -> Result<Vec<Change>> {
    let f = SettlementRecord::F;
    let filter = DimFilter::new()
        .dim(f.counterparty, &key.buyer)
        .dim(f.contract, &key.contract)
        .dim(f.side, &Side::Customer);
    let q = MovementQuery::new(SettlementRecord::CODE, *org).filter(filter);
    net(ctx.movements_of::<SettlementRecord>(q)?)
}

/// The net change by each document at each moment; an exchange difference moves hryvnias only and
/// is none.
fn net(movements: Vec<(StoredMovement, SettlementRecord)>) -> Result<Vec<Change>> {
    let mut out: Vec<Change> = Vec::new();
    for (m, r) in movements {
        let cur = if m.sign < 0 { -r.cur() } else { r.cur() };
        match out.last_mut() {
            Some(c)
                if c.at.recorder_id == m.recorder_id
                    && c.at.moment == m.moment
                    && c.cur.currency() == cur.currency() =>
            {
                c.cur = c.cur.checked_add(cur)?;
            }
            _ => out.push(Change { at: m, cur }),
        }
    }
    out.retain(|c| !c.cur.is_zero());
    Ok(out)
}

fn event(
    ctx: &ReadCtx<'_>,
    timeline: &Timeline,
    key: BuyerKey,
    change: &Change,
    (changes, returns, goods): (&[Change], &[String], &mut Goods<'_, '_>),
) -> Result<Event> {
    let recorder = change.at.recorder_id;
    let amount = change.cur.abs().amount();
    let money = sale_money(ctx, &recorder, key.buyer)?;
    if change.cur.is_positive() {
        return Ok(if money.back {
            Event::Back(amount)
        } else {
            Event::Sale(amount)
        });
    }
    let doc = ctx.document_opt(&recorder)?;
    if doc.as_ref().is_some_and(|d| returns.contains(&d.doc_type)) {
        let back = goods.brought_back(&recorder)?;
        let sale = back.first().and_then(|b| b.sale);
        let of = sale.and_then(|s| sale_among(changes, &s));
        return Ok(Event::Return { of, amount });
    }
    if !money.received {
        // A lower price of a sale: the document made on its basis.
        let basis = doc.and_then(|d| d.based_on);
        if let Some(of) = basis.and_then(|b| sale_among(changes, &b)) {
            return Ok(Event::Return {
                of: Some(of),
                amount,
            });
        }
    }
    // An advance of the opening balances is money received before the program.
    let is_money = money.received || change_is(ctx, &recorder, OPENING_BALANCE)?;
    Ok(Event::Paid {
        amount,
        income: is_money && general_on(timeline, change.at.moment.date),
    })
}

fn change_is(ctx: &ReadCtx<'_>, recorder: &Id, doc_type: &str) -> Result<bool> {
    Ok(ctx
        .document_opt(recorder)?
        .is_some_and(|d| d.doc_type == doc_type))
}

/// Whether the entrepreneur is on the general system on the day.
pub fn general_on(timeline: &Timeline, date: Date) -> bool {
    timeline.general_on(date)
}

/// The money between the organization and the buyer in a document.
#[derive(Default)]
pub(crate) struct SaleMoney {
    pub received: bool,
    pub back: bool,
    /// The money received and the VAT in it by the document.
    pub amount: Amount,
    pub vat: Amount,
    /// The money returned and the VAT in it.
    pub back_amount: Amount,
    pub back_vat: Amount,
}

pub(crate) fn sale_money(
    ctx: &ReadCtx<'_>,
    recorder: &Id,
    buyer: Ref<Counterparty>,
) -> Result<SaleMoney> {
    let mut out = SaleMoney::default();
    for m in ctx.recorder_movements(recorder)? {
        if m.register != NatureRecord::CODE {
            continue;
        }
        let r = NatureRecord::from_reg_row(&m.row)?;
        if r.counterparty != Some(buyer) || !is_sale(r.nature) {
            continue;
        }
        if m.sign < 0 {
            out.back = true;
            out.back_amount += r.gross_sale;
            out.back_vat += r.vat;
        } else {
            out.received = true;
            out.amount += r.gross_sale;
            out.vat += r.vat;
        }
    }
    Ok(out)
}

fn is_sale(nature: MoneyNature) -> bool {
    matches!(
        nature,
        MoneyNature::Sale
            | MoneyNature::CardSale
            | MoneyNature::AcquirerCredit
            | MoneyNature::AgentCredit
            | MoneyNature::OtherIncome
    )
}
