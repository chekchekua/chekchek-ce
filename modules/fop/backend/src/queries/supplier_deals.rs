//! The settlements of a contract with a supplier as the events of the matching of payments
//! ([`crate::domain::payment_matching`]): what each receipt brought, what each payment paid. The
//! calculator of the expenses and the closing step of the general system read them.

use std::collections::HashSet;

use module_sdk_ledger::acc;
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::cash::{MoneyNature, NatureRecord};
use module_sdk_ledger::invariants::is_stock_account;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::ports::{AssetUsage, PurchaseCost};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{SettlementRecord, Side};
use module_sdk_ledger::stock::valued_register;
use module_sdk_ledger::typed::{Ref, RegisterRecord};

use crate::domain::payment_matching::{
    Event, Matching, Part, Purpose, Subject, match_payments, share, split,
};
use crate::extensions::supplier_payment::purpose_of;
use crate::model::status::Timeline;

/// A contract with a supplier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DealKey {
    pub supplier: Ref<Counterparty>,
    pub contract: Ref<Contract>,
}

/// The money of a payment in hryvnias.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Money {
    pub gross: Amount,
    /// The VAT that is no expense: only of an entrepreneur registered as a VAT payer on the day of
    /// the payment (п. 177.3 ПКУ). For another one it is a part of the price.
    pub vat: Amount,
}

impl Money {
    /// The share of the money that falls on `part` of `whole`.
    fn part(self, part: Amount, whole: Amount) -> Money {
        Money {
            gross: share(self.gross, part, whole),
            vat: share(self.vat, part, whole),
        }
    }
}

/// What a part of a receipt is in the books.
#[derive(Debug, Clone, Default)]
pub struct PartFacts {
    pub asset: Option<Ref<FixedAsset>>,
    /// A low-value object is an expense when it is in use: the movement that put it into use
    /// (`Some(None)`: it is not yet).
    pub low_value: Option<Option<StoredMovement>>,
}

/// One step of the settlements: the net change made by a document.
pub struct Step {
    pub at: StoredMovement,
    /// The parts of a receipt.
    pub parts: Vec<PartFacts>,
    /// The money of a payment.
    pub paid: Money,
    /// The money of a payment in the currency of the contract.
    amount: Amount,
}

/// The settlements of a contract, matched.
pub struct SupplierDeal {
    pub key: DealKey,
    pub steps: Vec<Step>,
    pub events: Vec<(Date, Event)>,
    pub matching: Matching,
}

impl SupplierDeal {
    /// Reads the settlements through `through` (all of them without it).
    pub fn load(
        ctx: &ReadCtx<'_>,
        org: &Id,
        key: DealKey,
        through: Option<MomentBound>,
    ) -> Result<Self> {
        let timeline = Timeline::load(ctx, org)?;
        let mut steps = Vec::new();
        let mut events = Vec::new();
        for change in changes(ctx, org, key, through)? {
            let date = change.at.moment.date;
            let (mut step, event) = step(ctx, org, key, change, &steps)?;
            if !timeline.vat_payer_on(date) {
                step.paid.vat = Amount::ZERO;
            }
            steps.push(step);
            events.push((date, event));
        }
        let matching = match_payments(&events);
        Ok(SupplierDeal {
            key,
            steps,
            events,
            matching,
        })
    }

    /// The money of an amount of a payment, VAT included.
    pub fn gross(&self, payment: usize, amount: Amount) -> Amount {
        self.money(payment, amount, Amount::ZERO).gross
    }

    /// The money of a part `amount` of a payment, `before` it already matched: the parts of a
    /// payment make the whole of it to a kopeck.
    pub fn money(&self, payment: usize, amount: Amount, before: Amount) -> Money {
        let step = &self.steps[payment];
        let of = |total: Amount| {
            share(total, before + amount, step.amount) - share(total, before, step.amount)
        };
        Money {
            gross: of(step.paid.gross),
            vat: of(step.paid.vat),
        }
    }
}

/// The contract with a supplier of a key of `settlements`.
pub fn supplier_deal(key: &DimKey) -> Result<Option<DealKey>> {
    deal_key(key.dim(0), key.dim(1), key.dim(2))
}

fn deal_key(
    supplier: Option<&str>,
    contract: Option<&str>,
    side: Option<&str>,
) -> Result<Option<DealKey>> {
    let (Some(supplier), Some(contract), Some(Side::Supplier)) = (
        module_sdk_ledger::stored_id(supplier, "вимір «Контрагент» регістра")?,
        module_sdk_ledger::stored_id(contract, "вимір «Договір» регістра")?,
        side.and_then(Side::parse),
    ) else {
        return Ok(None);
    };
    Ok(Some(DealKey {
        supplier: Ref::new(supplier),
        contract: Ref::new(contract),
    }))
}

/// The contracts with suppliers settled through `through` (all of them without it).
pub fn deals(ctx: &ReadCtx<'_>, org: &Id, through: Option<MomentBound>) -> Result<Vec<DealKey>> {
    let mut out: Vec<DealKey> = Vec::new();
    let mut seen = HashSet::new();
    let filter = DimFilter::new().dim(SettlementRecord::F.side, &Side::Supplier);
    for m in ctx.movements(&query(org, filter, through))? {
        if let Some(key) = deal_of(&m)?
            && seen.insert(key)
        {
            out.push(key);
        }
    }
    Ok(out)
}

/// The contracts with suppliers that the document `recorder` moves.
pub fn deals_of(ctx: &ReadCtx<'_>, recorder: &Id) -> Result<Vec<DealKey>> {
    let mut out = Vec::new();
    for m in ctx.recorder_movements(recorder)? {
        if m.register == SettlementRecord::CODE {
            out.extend(deal_of(&m)?);
        }
    }
    Ok(out)
}

/// The contract with a supplier of a movement of `settlements`.
fn deal_of(m: &StoredMovement) -> Result<Option<DealKey>> {
    let f = SettlementRecord::F;
    deal_key(
        m.row.dim(f.counterparty.name()),
        m.row.dim(f.contract.name()),
        m.row.dim(f.side.name()),
    )
}

fn query(org: &Id, filter: DimFilter, through: Option<MomentBound>) -> MovementQuery {
    let q = MovementQuery::new(SettlementRecord::CODE, *org).filter(filter);
    match through {
        Some(bound) => q.through(bound),
        None => q,
    }
}

/// The net change of the settlements by one document at one moment.
struct Change {
    at: StoredMovement,
    /// In the currency of the contract: more owed to the supplier is positive.
    cur: CurAmount,
    uah: Amount,
}

/// The changes in time order; an exchange difference moves hryvnias only and is none.
fn changes(
    ctx: &ReadCtx<'_>,
    org: &Id,
    key: DealKey,
    through: Option<MomentBound>,
) -> Result<Vec<Change>> {
    let f = SettlementRecord::F;
    let filter = DimFilter::new()
        .dim(f.counterparty, &key.supplier)
        .dim(f.contract, &key.contract)
        .dim(f.side, &Side::Supplier);
    let mut out: Vec<Change> = Vec::new();
    for (m, r) in ctx.movements_of::<SettlementRecord>(query(org, filter, through))? {
        let cur = if m.sign < 0 { -r.cur() } else { r.cur() };
        let uah = if m.sign < 0 { -r.amount } else { r.amount };
        match out.last_mut() {
            Some(c)
                if c.at.recorder_id == m.recorder_id
                    && c.at.moment == m.moment
                    && c.cur.currency() == cur.currency() =>
            {
                c.cur = c.cur.checked_add(cur)?;
                c.uah += uah;
            }
            _ => out.push(Change { at: m, cur, uah }),
        }
    }
    out.retain(|c| !c.cur.is_zero());
    Ok(out)
}

/// The event of a change.
fn step(
    ctx: &ReadCtx<'_>,
    org: &Id,
    key: DealKey,
    change: Change,
    before: &[Step],
) -> Result<(Step, Event)> {
    let recorder = change.at.recorder_id;
    let amount = change.cur.abs().amount();
    let money = purchase_money(ctx, &recorder, key.supplier)?;
    let mut parts = Vec::new();
    let mut paid = Money::default();
    let event = if change.cur.is_positive() && money.returned {
        Event::MoneyBack(amount)
    } else if change.cur.is_positive() {
        let (facts, of) = receipt_parts(ctx, org, key, &change)?;
        parts = facts;
        Event::Receipt(of)
    } else if money.paid.gross.is_positive() {
        let whole = settled_by(ctx, &recorder, key.supplier)?;
        paid = money.paid.part(-change.uah, whole);
        let purpose = purpose(ctx, &recorder)?;
        Event::Payment { amount, purpose }
    } else {
        match lowering(ctx, &recorder)? {
            Some(doc) => Event::Lowered {
                amount,
                receipt: receipt_of(ctx, &doc, before)?,
            },
            None => Event::Settled(amount),
        }
    };
    let at = change.at;
    let step = Step {
        at,
        parts,
        paid,
        amount,
    };
    Ok((step, event))
}

/// The money between the organization and the supplier in a document.
#[derive(Default)]
struct DocumentMoney {
    paid: Money,
    returned: bool,
}

fn purchase_money(
    ctx: &ReadCtx<'_>,
    recorder: &Id,
    supplier: Ref<Counterparty>,
) -> Result<DocumentMoney> {
    let mut out = DocumentMoney::default();
    for m in ctx.recorder_movements(recorder)? {
        if m.register != NatureRecord::CODE {
            continue;
        }
        let r = NatureRecord::from_reg_row(&m.row)?;
        if r.counterparty != Some(supplier) || r.nature != MoneyNature::Purchase {
            continue;
        }
        if m.sign < 0 {
            out.paid.gross += r.gross_sale;
            out.paid.vat += r.vat.min_of(r.gross_sale);
        } else {
            out.returned = true;
        }
    }
    Ok(out)
}

/// What a document settled with the supplier in hryvnias under all its contracts.
fn settled_by(ctx: &ReadCtx<'_>, recorder: &Id, supplier: Ref<Counterparty>) -> Result<Amount> {
    let currencies = ctx.currencies();
    let mut sum = Amount::ZERO;
    for m in ctx.recorder_movements(recorder)? {
        if m.register != SettlementRecord::CODE {
            continue;
        }
        let r = SettlementRecord::from_movement_in(&m, &currencies)?;
        if r.side == Side::Supplier && r.counterparty == Some(supplier) {
            sum += if m.sign < 0 { r.amount } else { -r.amount };
        }
    }
    Ok(sum)
}

/// What the accountant said the payment is for.
fn purpose(ctx: &ReadCtx<'_>, recorder: &Id) -> Result<Option<Purpose>> {
    match ctx.document_opt(recorder)? {
        Some(doc) => purpose_of(&doc),
        None => Ok(None),
    }
}

/// The document, if it returns goods to the supplier or lowers their price.
fn lowering(ctx: &ReadCtx<'_>, recorder: &Id) -> Result<Option<Document>> {
    let lowers = |d: &Document| {
        [
            Cap::SupplyReturn(Side::Supplier),
            Cap::SupplyPriceChange(Side::Supplier),
        ]
        .into_iter()
        .any(|cap| ctx.app().documents_with(cap).contains(&d.doc_type))
    };
    Ok(ctx.document_opt(recorder)?.filter(lowers))
}

/// The step of the receipt whose goods the document returns or makes cheaper: the one it is based
/// on or names, or the batch its goods are of.
fn receipt_of(ctx: &ReadCtx<'_>, doc: &Document, steps: &[Step]) -> Result<Option<usize>> {
    let mut named: Vec<String> = doc.based_on.iter().map(ToString::to_string).collect();
    named.extend(doc.header.values().filter_map(|v| Some(v.as_str()?.into())));
    for m in ctx.recorder_movements(&doc.id)? {
        if let Some(register) = valued_register(ctx.app(), &m.register) {
            named.extend(m.row.dim(register.batch).map(Into::into));
        }
    }
    Ok(steps
        .iter()
        .position(|s| !s.parts.is_empty() && named.contains(&s.at.recorder_id.to_string())))
}

/// What a receipt brought, by the debit of its entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Brought {
    /// The capital investments of an asset (Інструкція № 291, рах. 15).
    Capital(Capital),
    /// Goods and materials that the stock keeps.
    Goods,
    Other,
}

/// The parts of a receipt by its entries against the supplier: the capital investments, the goods
/// and the rest. The debt is split in proportion to the cost without VAT.
fn receipt_parts(
    ctx: &ReadCtx<'_>,
    org: &Id,
    key: DealKey,
    change: &Change,
) -> Result<(Vec<PartFacts>, Vec<Part>)> {
    let chart = ctx.chart()?;
    let keeps_stock = moves_stock(ctx, &change.at.recorder_id)?;

    let mut costs: Vec<(Brought, Amount)> = Vec::new();
    for stored in ctx.recorder_entries(&change.at.recorder_id)? {
        let entry = &stored.entry;
        // VAT is no cost of its own: it follows the parts.
        if !owed_to(entry, key) || acc::TAX_SETTLEMENTS.covers(&entry.dr) {
            continue;
        }
        let of_shop = chart.is_under(entry.dr.code(), acc::GOODS_IN_RETAIL.code());
        let of = match capital(ctx, org, entry, &change.at)? {
            Some(capital) => Brought::Capital(capital),
            None if of_shop || (keeps_stock && is_stock_account(&chart, entry.dr.code())) => {
                Brought::Goods
            }
            None => Brought::Other,
        };
        match costs.iter_mut().find(|(c, _)| *c == of) {
            Some((_, sum)) => *sum += entry.amount,
            None => costs.push((of, entry.amount)),
        }
    }
    costs.retain(|(_, sum)| sum.is_positive());
    if costs.is_empty() {
        costs.push((Brought::Other, change.cur.amount()));
    }

    let weights: Vec<Amount> = costs.iter().map(|(_, sum)| *sum).collect();
    let mut facts = Vec::with_capacity(costs.len());
    let mut parts = Vec::with_capacity(costs.len());
    for ((of, _), amount) in costs.iter().zip(split(change.cur.amount(), &weights)) {
        parts.push(Part {
            subject: match of {
                Brought::Capital(c) if c.cost == PurchaseCost::FixedAsset => Subject::Asset,
                Brought::Goods => Subject::Goods,
                Brought::Capital(_) | Brought::Other => Subject::Other,
            },
            amount,
        });
        facts.push(match of {
            Brought::Capital(c) => part_facts(ctx, org, *c)?,
            Brought::Goods | Brought::Other => PartFacts::default(),
        });
    }
    Ok((facts, parts))
}

/// The capital investments of a receipt: of the asset, when the entry names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Capital {
    asset: Option<Ref<FixedAsset>>,
    cost: PurchaseCost,
}

fn capital(
    ctx: &ReadCtx<'_>,
    org: &Id,
    entry: &GlEntry,
    at: &StoredMovement,
) -> Result<Option<Capital>> {
    if !acc::CAPITAL_INVESTMENTS.covers(&entry.dr) {
        return Ok(None);
    }
    let asset = acc::CAPITAL_INVESTMENTS.dr_analytics(entry)?.flatten();
    let cost = match (asset, ctx.port::<dyn AssetUsage>()) {
        (Some(asset), Some(assets)) => {
            assets.purchase_cost(ctx, org, asset, MomentBound::Through(at.moment))?
        }
        // The costs of an object not named yet: they will be its initial cost (пп. 177.4.6 ПКУ).
        _ => PurchaseCost::FixedAsset,
    };
    Ok(Some(Capital { asset, cost }))
}

/// Whether the document moved the stock: the goods it does not keep (a receipt without
/// quantities) are followed by no costing.
fn moves_stock(ctx: &ReadCtx<'_>, recorder: &Id) -> Result<bool> {
    Ok(ctx
        .recorder_movements(recorder)?
        .iter()
        .any(|m| valued_register(ctx.app(), &m.register).is_some()))
}

fn part_facts(ctx: &ReadCtx<'_>, org: &Id, of: Capital) -> Result<PartFacts> {
    let Capital {
        asset: Some(asset),
        cost,
    } = of
    else {
        return Ok(PartFacts::default());
    };
    let low_value = match (cost, ctx.port::<dyn AssetUsage>()) {
        (PurchaseCost::LowValue, Some(assets)) => Some(assets.first_use(ctx, org, asset)?),
        _ => None,
    };
    Ok(PartFacts {
        asset: Some(asset),
        low_value,
    })
}

/// Whether the entry adds to the debt to the supplier of the contract.
fn owed_to(entry: &GlEntry, key: DealKey) -> bool {
    [acc::SUPPLIERS.any(), acc::FOREIGN_SUPPLIERS.any()]
        .iter()
        .any(|a| a.covers(&entry.cr))
        && entry.cr_sub[0].as_deref() == Some(key.supplier.id().to_string().as_str())
        && entry.cr_sub[1]
            .as_deref()
            .is_none_or(|c| c == key.contract.id().to_string())
}
