//! The calculator of the conditional supply ([`ConditionalSupply`]): the entries of the liabilities
//! of п. 198.5 ПКУ and the events of the consolidated tax invoice, from the cost that the provider
//! of the costing protocol wrote off.
//!
//! A document is rebuilt in three steps: [`WrittenOff`] reads what the provider wrote off per row,
//! [`Liabilities`] charges the marked requests on it, row by row, and then writes one event per
//! target, rate and date.

use std::collections::{BTreeMap, BTreeSet};

use kernel::{Amount, Date, Exact, Id, Moment, MomentBound, Qty, Rounding};
use serde_json::Value;

use super::{
    BatchCosts, ConditionalLine, ConditionalMark, ConditionalTarget, Covered, Use, costs_of,
    deferred, event_of, is_marked, liability, mark_of, priced_cost, taxed_cost, uncovered,
};
use crate::accounting::chart::acc;
use crate::accounting::stock::register::StockRecord;
use crate::accounting::stock::{COSTING, COVER_COST, COVER_OF, CoverCost, ValuedLayout, store};
use crate::accounting::vat::VatRates;
use crate::accounting::vat::compensated::{CoverCredit, LossPart, Losses, cover_credit};
use crate::accounting::vat::goods_vat::GOODS_VAT_BY_ROWS;
use crate::accounting::vat::liability::{direct, vat_tax_id};
use crate::accounting::vat::non_credit::{NonCredit, Taken};
use crate::accounting::vat::rates::VatRate;
use crate::ctx::ReadCtx;
use crate::gl::GlEntry;
use crate::kinds::Item;
use crate::platform::document::{CostingRequest, Document, MovementSet};
use crate::platform::error::{Error, Result};
use crate::platform::ledger::calc::{Calculator, DimKey, Reads, Writes};
use crate::platform::ledger::derived::DerivedTx;
use crate::platform::ledger::registers::{Recorder, StoredMovement};
use crate::posting::PostingReads;
use crate::typed::{Account, AnyDocRef, AnyItemRef, Ref};

/// The accounts the calculator writes: Дт <write-off> Кт 641, or 643 in the earlier scheme, and
/// 949, the debit of the compensating liabilities of a sale ([`super::attrs_of`]).
const WRITTEN_ACCOUNTS: &[&str] = &[
    acc::TAXES.code(),
    acc::TAX_LIABILITIES.code(),
    acc::OTHER_OPERATING_EXPENSE_ITEMS.code(),
];

/// The calculator of the conditional supply of a module (п. 198.5 «г» ПКУ). For every document with
/// costing requests marked [`attrs`](super::attrs) in the valued `registers`, it books per row Dt <the debit of
/// the request, with its subconto> Ct 643, re-accounted on the account of the scheme in force
/// ([`liability::direct`](crate::accounting::vat::liability::direct)), on
/// `max(the cost written off, the base entered)` at the rate of the row ([`liability`]), and
/// records per rate the event of the consolidated tax invoice of type 13 ([`event`](super::event)). It runs after
/// the provider of the costing protocol ([`COSTING`]) in the same round, because the cost is known
/// only after the issue is valued. `mod-inventory` registers it as `inventory.conditional` on
/// `stock` (the write-offs of the warehouse), `mod-consignment` as `consignment.conditional` on
/// `consignment.stock_at_agents` (a shortage at a commission agent or a processor).
pub struct ConditionalSupply {
    /// The source of the entries and movements (`<module>_conditional`).
    pub code: &'static str,
    /// The valued registers whose issues the calculator reads.
    pub registers: &'static [&'static str],
    /// What it reads besides the books (`Calculator::reads`). Which list a catalog goes into
    /// depends on the registers (the counterparty is a dimension of the stock at the agents, not of
    /// `stock`).
    pub reads: Reads,
}

impl Calculator for ConditionalSupply {
    fn code(&self) -> &str {
        self.code
    }

    fn reads(&self) -> Reads {
        self.reads
    }

    fn label(&self) -> Option<&str> {
        Some("ПЗ з ПДВ за п. 198.5 ПКУ")
    }

    /// The uses of the periods closed or filed before the update keep the liabilities by the
    /// document of the purchase ([`GOODS_VAT_BY_ROWS`]).
    fn verified_after(&self, ctx: &ReadCtx<'_>, org: &Id) -> Result<Option<Date>> {
        crate::rule_start::fixed_through(ctx, org, &GOODS_VAT_BY_ROWS)
    }

    fn watches(&self) -> &[&str] {
        self.registers
    }

    /// It reads the cost the provider has just written off in the same round (a module tested
    /// without the provider has no cost to read).
    fn after_if_registered(&self) -> &[&'static str] {
        &[COSTING]
    }

    /// Dt <the debit of the request> Ct 641 and the `vat_events` event of the
    /// consolidated tax invoice of type 13.
    fn writes(&self) -> Writes {
        Writes {
            registers: &["vat_events"],
            accounts: WRITTEN_ACCOUNTS,
            request_accounts: true,
            ..Writes::NOTHING
        }
    }

    fn recalc(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        keys: &[DimKey],
        from: Moment,
    ) -> Result<()> {
        let mut recorders: BTreeSet<Id> = BTreeSet::new();
        let mut seen = BTreeSet::new();
        for key in keys {
            if !self.registers.contains(&key.register.as_str()) {
                continue;
            }
            let layout = ValuedLayout::of(tx.app(), &key.register)?;
            let Some(k) = layout.key_of_dims(&key.dims)? else {
                continue;
            };
            if !seen.insert(k.clone()) {
                continue;
            }
            for r in tx.costing_requests_at(
                org,
                k.register,
                &k.location,
                AnyItemRef(k.item),
                Some(MomentBound::Before(from)),
            )? {
                if is_marked(&r.request) {
                    recorders.insert(r.recorder_id);
                }
            }
            // When a receipt covers an earlier document's shortage and so corrects its cost, that
            // document's liabilities change on the date of the correction.
            let layouts = store::Layouts::of(tx.app())?;
            recorders.extend(store::cover_recorders_shared(tx, &layouts, org, &k, from)?);
        }
        for id in recorders {
            self.rebuild(tx, &id)?;
        }
        Ok(())
    }
}

/// Why the base of a conditional supply row changes on a date after its use. A receipt corrected
/// the cost of the units the row took beyond the stock, and the reason depends on what the receipt
/// brings to them ([`CoverCredit`]). The order of the variants is the order of
/// the entries on one date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum CoverWhy {
    /// The credit is there: the base follows the cost.
    Cost,
    /// There is no credit to compensate, so the provisional base is removed.
    NoCredit,
    /// The credit is pending, so the provisional base is removed on the date of the cover.
    Pending,
    /// The tax invoice of the purchase was registered: the purchase cost on that date.
    Registered,
    /// ст. 199: the purchase cost × the share of the taxable supplies.
    Mixed,
}

/// Returns how a row's base changes when its cost is corrected by `delta` (a correction on `at`
/// with the attributes `attrs`). The result depends on what the receipt brings to the units
/// ([`cover_credit`]): the date of the receipt, the registration and the share.
/// The units that the receipt brought without VAT lose their provisional base; the others follow
/// their credit at their own purchase price.
/// Every correction of the cost of an issue carries the units and their provisional cost
/// (`COVER_COST`), whether from its own shortage or from provisional units passed on by another
/// key. Without them, only the cost changes.
fn cover_changes(
    ctx: &dyn PostingReads,
    org: &Id,
    item: Ref<Item>,
    attrs: Option<&Value>,
    delta: Amount,
    at: Moment,
) -> Result<Vec<(Moment, CoverWhy, Amount)>> {
    let Some(cost) = attrs.and_then(|a| a.get(COVER_COST)) else {
        return Ok(vec![(at, CoverWhy::Cost, delta)]);
    };
    let by = attrs
        .and_then(|a| a.get(COVER_OF))
        .and_then(Value::as_str)
        .ok_or_else(|| Error::internal(format!("«{COVER_COST}» без «{COVER_OF}»")))?;
    let by = Id::parse(by).map_err(|e| Error::internal(format!("«{COVER_OF}» «{by}»: {e}")))?;
    let cost: CoverCost = serde_json::from_value(cost.clone())
        .map_err(|e| Error::internal(format!("«{COVER_COST}»: {e}")))?;
    let cover = cover_credit(ctx, org, AnyDocRef(by), item, at.date)?;
    // The provisional cost lies evenly on the units; the units with VAT of a receipt of both kinds
    // take the price of their rows.
    let (provisional, without_vat) = cover.goods.split_even(cost.provisional);
    let actual = match cover.with_vat {
        Some((qty, amount)) => cover.goods.split(cost.qty).0.share_of(qty, amount),
        None => cost.provisional + delta,
    };
    let mut out = Vec::new();
    if !without_vat.is_zero() {
        out.push((at, CoverWhy::NoCredit, -without_vat));
    }
    if cover.goods.is_without_vat() {
        return Ok(out);
    }
    match cover.credit {
        CoverCredit::Credited => out.push((at, CoverWhy::Cost, actual - provisional)),
        CoverCredit::NoCredit => out.push((at, CoverWhy::NoCredit, -provisional)),
        CoverCredit::Pending(None) => out.push((at, CoverWhy::Pending, -provisional)),
        CoverCredit::Pending(Some(registered)) => out.extend([
            (at, CoverWhy::Pending, -provisional),
            (Moment::end_of(registered), CoverWhy::Registered, actual),
        ]),
        CoverCredit::Mixed(share) => out.push((
            at,
            CoverWhy::Mixed,
            actual.mul_dec(share.fraction()) - provisional,
        )),
    }
    Ok(out)
}

impl ConditionalSupply {
    /// Rebuilds the entries and events of the conditional supply of one document.
    fn rebuild(&self, tx: &mut DerivedTx<'_, '_>, id: &Id) -> Result<()> {
        tx.delete_gl_entries(id, None)?;
        tx.delete_movements(id, None)?;

        let Some(doc) = tx.document_opt(id)? else {
            return Ok(());
        };
        let requests = self.marked_requests(tx, id)?;
        if requests.is_empty() {
            return Ok(());
        }

        let set = {
            let read = tx.read();
            let written_off = WrittenOff::read(&read, &doc, self.registers)?;
            let mut liabilities = Liabilities::of(&read, &doc)?;
            for request in &requests {
                liabilities.charge(request, &written_off)?;
            }
            liabilities.into_set()
        };
        if set.is_empty() {
            return Ok(());
        }
        let recorder = Recorder {
            id: doc.id,
            org: doc.org,
            moment: doc.moment(),
        };
        tx.write_movements(&recorder, set)
    }

    /// The costing requests of the document in the watched registers that bear the liabilities.
    fn marked_requests(&self, tx: &DerivedTx<'_, '_>, id: &Id) -> Result<Vec<CostingRequest>> {
        Ok(tx
            .recorder_costing_requests(id)?
            .into_iter()
            .map(|r| r.request)
            .filter(|r| self.registers.contains(&r.register.as_str()) && is_marked(r))
            .collect())
    }
}

/// A row of a document in a valued register: `(register, line)`.
type RowKey = (String, i64);

/// What the provider of the costing wrote off for the rows of a document.
#[derive(Default)]
pub(in crate::accounting::vat) struct WrittenOff {
    /// The cost of the issue itself that bore input VAT. A later correction of it by a receipt that
    /// covered the shortage of the issue (`COVER_OF`) is not in it: that changes the liabilities on
    /// its own date (п. 189.1 ПКУ: the base is the purchase cost, which the receipt made known).
    cost: BTreeMap<RowKey, Amount>,
    /// The same cost per batch.
    batches: BTreeMap<RowKey, BatchCosts>,
    /// The changes of the base, per moment and reason, made by cost corrections of the units the
    /// row took beyond the stock ([`cover_changes`]).
    corrections: BTreeMap<RowKey, BTreeMap<(Moment, CoverWhy), Amount>>,
}

/// The part of the cost of a row that bore no input VAT, not rounded, in all and per batch.
type NoCreditCost = (Exact, BTreeMap<Id, Exact>);

impl WrittenOff {
    pub(in crate::accounting::vat) fn read(
        ctx: &dyn PostingReads,
        doc: &Document,
        registers: &[&str],
    ) -> Result<Self> {
        let mut non_credit = NonCredit::of(ctx, doc);
        let mut out = WrittenOff::default();
        let mut no_credit: BTreeMap<RowKey, NoCreditCost> = BTreeMap::new();

        for m in ctx.recorder_movements(&doc.id)? {
            if m.source != COSTING || !registers.contains(&m.register.as_str()) {
                continue;
            }
            if m.attrs.as_ref().is_some_and(|a| a.get(COVER_OF).is_some()) {
                out.add_correction(ctx, doc, &m)?;
                continue;
            }
            if m.sign >= 0 {
                continue;
            }

            let batch = out.add_issue(ctx, &m)?;
            let share = no_credit_share(&mut non_credit, &m)?;
            if !share.is_zero() {
                let (total, per_batch) = no_credit.entry(row_of(&m)).or_default();
                *total += share;
                if let Some(batch) = batch {
                    *per_batch.entry(batch).or_insert(Exact::ZERO) += share;
                }
            }
        }

        out.exclude_no_credit(&no_credit);
        Ok(out)
    }

    /// Adds the cost of an issue to its row and returns its batch.
    fn add_issue(&mut self, ctx: &dyn PostingReads, m: &StoredMovement) -> Result<Option<Id>> {
        let layout = ValuedLayout::of(ctx.app(), &m.register)?;
        let amount = m.row.amount(layout.amount_name)?;
        *self.cost.entry(row_of(m)).or_insert(Amount::ZERO) += amount;

        let batch = m.row.dim_id(layout.batch_name)?;
        if let Some(batch) = batch {
            let (batch_qty, batch_amount) = self
                .batches
                .entry(row_of(m))
                .or_default()
                .entry(batch)
                .or_insert((Qty::ZERO, Amount::ZERO));
            *batch_qty += m.row.qty(layout.qty_name)?;
            *batch_amount += amount;
        }
        Ok(batch)
    }

    /// Adds the changes of the base that a correction of the cost by a covering receipt makes.
    fn add_correction(
        &mut self,
        ctx: &dyn PostingReads,
        doc: &Document,
        m: &StoredMovement,
    ) -> Result<()> {
        // An additional charge is an expense, a reversal a receipt without quantity.
        let layout = ValuedLayout::of(ctx.app(), &m.register)?;
        let amount = m.row.amount(layout.amount_name)?;
        let delta = if m.sign < 0 { amount } else { -amount };
        let item = m.row.dim_id(layout.item_name)?.ok_or_else(|| {
            Error::internal(format!("рух регістру «{}» без номенклатури", m.register))
        })?;

        let changes = cover_changes(
            ctx,
            &doc.org,
            Ref::new(item),
            m.attrs.as_ref(),
            delta,
            m.moment,
        )?;
        for (at, why, change) in changes {
            *self
                .corrections
                .entry(row_of(m))
                .or_default()
                .entry((at, why))
                .or_insert(Amount::ZERO) += change;
        }
        Ok(())
    }

    /// The cost of the row of `request` and of its batches (none under the average cost).
    pub(in crate::accounting::vat) fn of_row(
        &self,
        request: &CostingRequest,
    ) -> (Amount, Option<&BatchCosts>) {
        let key = (request.register.clone(), request.line_no);
        // saturate: a row without a written cost has none
        let cost = self.cost.get(&key).copied().unwrap_or(Amount::ZERO);
        (cost, self.batches.get(&key))
    }

    /// Leaves the cost bought with VAT: the cost written off less the part without input VAT, per
    /// row and per batch of it, each not below zero.
    fn exclude_no_credit(&mut self, no_credit: &BTreeMap<RowKey, NoCreditCost>) {
        let less =
            |cost: Amount, part: &Exact| (cost - part.round(Rounding::Kopeck)).max_of(Amount::ZERO);
        for (row, (total, per_batch)) in no_credit {
            if let Some(cost) = self.cost.get_mut(row) {
                *cost = less(*cost, total);
            }
            let Some(batches) = self.batches.get_mut(row) else {
                continue;
            };
            for (batch, share) in per_batch {
                if let Some((_, amount)) = batches.get_mut(batch) {
                    *amount = less(*amount, share);
                }
            }
        }
    }
}

fn row_of(m: &StoredMovement) -> RowKey {
    (m.register.clone(), m.line_no)
}

/// Returns the part of the cost of an issue that bore no input VAT: a delivery bought without VAT
/// in the cost of a batch bought with VAT ([`NonCredit`]). Only the goods of `stock` have one.
fn no_credit_share(non_credit: &mut NonCredit<'_>, m: &StoredMovement) -> Result<Exact> {
    let f = StockRecord::F;
    if m.register != StockRecord::CODE {
        return Ok(Exact::ZERO);
    }
    let Some(item) = m.row.dim(f.item.name()) else {
        return Ok(Exact::ZERO);
    };
    non_credit.share(&Taken {
        warehouse: m.row.dim(f.warehouse.name()).map(str::to_string),
        item: item.to_string(),
        batch: m.row.dim(f.batch.name()).map(str::to_string),
        qty: m.row.qty(f.qty.name())?,
    })
}

/// The base of the liabilities and the VAT on it.
#[derive(Debug, Clone, Copy)]
struct BaseVat {
    base: Amount,
    vat: Amount,
}

impl BaseVat {
    const ZERO: BaseVat = BaseVat {
        base: Amount::ZERO,
        vat: Amount::ZERO,
    };

    /// The liability on `cost`; zero when there is none (a rate without VAT, nothing to charge).
    fn on(rates: &VatRates, line: &ConditionalLine, cost: Amount) -> BaseVat {
        match liability(rates, line, cost) {
            Some((base, vat)) => BaseVat { base, vat },
            None => BaseVat::ZERO,
        }
    }

    fn less(self, other: BaseVat) -> BaseVat {
        BaseVat {
            base: self.base - other.base,
            vat: self.vat - other.vat,
        }
    }

    fn add(&mut self, other: BaseVat) {
        self.base += other.base;
        self.vat += other.vat;
    }

    fn is_zero(self) -> bool {
        self.base.is_zero() && self.vat.is_zero()
    }
}

/// The liabilities of one document: its entries, and the sums of its events.
struct Liabilities<'a> {
    doc: &'a Document,
    /// The purchases of the lost goods.
    losses: Losses<'a>,
    rates: VatRates,
    /// The subconto of 641, the tax «ПДВ».
    tax: Option<String>,
    set: MovementSet,
    /// Per target, rate and date of a deferred part (none: at the use).
    at_use: BTreeMap<(ConditionalTarget, VatRate, Option<Date>), BaseVat>,
    /// The changes per target, rate and moment of a correction of the cost.
    corrected: BTreeMap<(ConditionalTarget, VatRate, Moment), BaseVat>,
}

impl<'a> Liabilities<'a> {
    fn of(ctx: &'a dyn PostingReads, doc: &'a Document) -> Result<Self> {
        Ok(Liabilities {
            doc,
            losses: Losses::of(ctx, doc),
            tax: vat_tax_id(ctx)?,
            rates: VatRates::on(ctx, doc.date)?,
            set: MovementSet::new(),
            at_use: BTreeMap::new(),
            corrected: BTreeMap::new(),
        })
    }

    /// Charges the liabilities of one row: the entries of the corrections of its cost, then those
    /// of the use itself and of its deferred parts.
    fn charge(&mut self, request: &CostingRequest, written_off: &WrittenOff) -> Result<()> {
        let Some(mark) = mark_of(request)? else {
            return Ok(());
        };
        if mark.by_purchases {
            return self.charge_loss(request, mark, written_off);
        }
        let mut covered = mark.covered();
        covered.costs = costs_of(request)?;
        let ConditionalMark {
            line,
            target,
            debit,
            purchase_base,
            purchases,
            compensated: _,
            without_vat: _,
            mixed: _,
            pending: _,
            taxed: _,
            by_purchases: _,
        } = mark;

        // The purchases in a product do not follow its cost, so a later correction of the cost
        // changes nothing.
        if let Some(purchases) = purchases {
            let row = ChargedRow {
                request,
                target,
                debit,
            };
            for (rate, base) in purchases {
                let line = ConditionalLine {
                    rate,
                    min_base: None,
                };
                let (cost, line) = charged_cost(request.qty, &covered, base, line, None);
                self.charge_use(&row, &line, cost, None);
            }
            return Ok(());
        }

        let key = (request.register.clone(), request.line_no);
        let (written, batches) = written_off.of_row(request);
        // For a product, the base is the purchase cost of its materials (п. 189.1 ПКУ). Under FIFO,
        // the cost of the batches themselves is used.
        let (written, by_batch) = match purchase_base {
            Some(base) => (base.min_of(written), None),
            None => (written, batches),
        };

        // The parts whose credit was pending at the use are charged on the date the tax invoice of
        // their purchase was registered (none while it is not).
        let deferred = deferred(request.qty, &covered, written, by_batch);
        let (written, line) = charged_cost(request.qty, &covered, written, line, by_batch);
        let row = ChargedRow {
            request,
            target,
            debit,
        };

        if let Some(corrections) = written_off.corrections.get(&key) {
            self.charge_corrections(&row, &line, written, corrections);
        }
        self.charge_use(&row, &line, written, None);
        for (registered, cost) in deferred {
            let line = ConditionalLine {
                rate: line.rate,
                min_base: None,
            };
            self.charge_use(&row, &line, cost, Some(registered));
        }
        Ok(())
    }

    /// Charges a loss on the purchases of the units written off, each part at its rate. The units
    /// beyond the stock are charged at the rate of the card, and so is a later correction of their
    /// cost.
    fn charge_loss(
        &mut self,
        request: &CostingRequest,
        mark: ConditionalMark,
        written_off: &WrittenOff,
    ) -> Result<()> {
        let parts = self
            .losses
            .parts(request, &mark, written_off.of_row(request))?;
        let ConditionalMark {
            line,
            target,
            debit,
            ..
        } = mark;
        let row = ChargedRow {
            request,
            target,
            debit,
        };

        let key = (request.register.clone(), request.line_no);
        if let Some(corrections) = written_off.corrections.get(&key) {
            let at_card = match parts.get(&line.rate) {
                Some(part) => part.base,
                None => Amount::ZERO,
            };
            let line = ConditionalLine {
                rate: line.rate,
                min_base: None,
            };
            self.charge_corrections(&row, &line, at_card, corrections);
        }
        for (rate, LossPart { qty: _, base }) in parts {
            let line = ConditionalLine {
                rate,
                min_base: None,
            };
            self.charge_use(&row, &line, base, None);
        }
        Ok(())
    }

    /// Applies the cost corrections of the units the row took beyond the stock. No part of these
    /// units was covered at the use (they had no batch), so each correction changes the row's
    /// liability by the liability on the cost through that correction minus the liability on the
    /// cost before it.
    fn charge_corrections(
        &mut self,
        row: &ChargedRow<'_>,
        line: &ConditionalLine,
        written: Amount,
        corrections: &BTreeMap<(Moment, CoverWhy), Amount>,
    ) {
        let mut through = written;
        for ((at, why), delta) in corrections {
            let before = BaseVat::on(&self.rates, line, through);
            through += *delta;
            let change = BaseVat::on(&self.rates, line, through).less(before);
            if change.is_zero() {
                continue;
            }

            self.corrected
                .entry((row.target, line.rate, *at))
                .or_insert(BaseVat::ZERO)
                .add(change);
            let what = correction_text(*why, *at, change.vat);
            let entry = row
                .entry(change.vat)
                .content(format!("{what}, {}", self.doc.number))
                .at(*at);
            self.set.entry(direct(entry, self.tax.as_deref()));
        }
    }

    /// Charges the liabilities on `cost`: at the use, or on the date `registered` for a part whose
    /// credit was pending at the use.
    fn charge_use(
        &mut self,
        row: &ChargedRow<'_>,
        line: &ConditionalLine,
        cost: Amount,
        registered: Option<Date>,
    ) {
        let charged = BaseVat::on(&self.rates, line, cost);
        if charged.vat.is_zero() {
            return;
        }

        let entry =
            row.entry(charged.vat)
                .content(use_text(row.target, &self.doc.number, registered));
        let entry = match registered {
            Some(date) => entry.at(Moment::end_of(date)),
            None => entry,
        };
        // The event books the liability of the conditional supply on 641.
        self.set.entry(direct(entry, self.tax.as_deref()));

        self.at_use
            .entry((row.target, line.rate, registered))
            .or_insert(BaseVat::ZERO)
            .add(charged);
    }

    /// The entries with the events of the consolidated tax invoice, one per target, rate and date.
    fn into_set(self) -> MovementSet {
        let Liabilities {
            doc,
            losses: _,
            rates,
            tax: _,
            mut set,
            at_use,
            corrected,
        } = self;

        for ((target, rate, date), BaseVat { base, vat }) in at_use {
            let event = event_of(target, &rates, rate, base, vat, &doc.doc_type);
            set.movement(match date {
                Some(date) => event.at(Moment::end_of(date)),
                None => event,
            });
        }

        // A decrease reverses the event of the use (its consolidated tax invoice is adjusted).
        for ((target, rate, at), change) in corrected {
            if change.is_zero() {
                continue;
            }
            let BaseVat { base, vat } = change;
            let mut event = event_of(target, &rates, rate, base.abs(), vat.abs(), &doc.doc_type);
            if vat.is_negative() || (vat.is_zero() && base.is_negative()) {
                event.sign = -1;
            }
            set.movement(event.at(at));
        }
        set
    }
}

/// A row that bears the liabilities.
struct ChargedRow<'a> {
    request: &'a CostingRequest,
    target: ConditionalTarget,
    /// The debit with its subconto when it is not the debit of the request.
    debit: Option<(String, Vec<String>)>,
}

impl ChargedRow<'_> {
    /// The entry of the liabilities: Дт <the debit of the row> Кт 643.
    fn entry(&self, vat: Amount) -> GlEntry {
        let credit = acc::TAX_LIABILITIES.account();
        let entry = match &self.debit {
            Some((account, subs)) => GlEntry::between(Account::stored(account), credit, vat)
                .dr_subs(subs.iter().cloned()),
            None => {
                let debit = Account::stored(&self.request.dr_account);
                let mut entry = GlEntry::between(debit, credit, vat);
                entry.dr_sub = self.request.dr_sub.clone();
                entry
            }
        };
        entry.line(self.request.line_no)
    }
}

/// Returns the cost of a row that charges the liabilities at the use, and its line for that part.
/// Under п. 198.5 ПКУ, neither the part whose input VAT the liabilities compensated at the purchase
/// nor the part bought without VAT charges anything ([`crate::accounting::vat::compensated`]).
pub(in crate::accounting::vat) fn charged_cost(
    qty: Qty,
    covered: &Covered,
    written: Amount,
    line: ConditionalLine,
    by_batch: Option<&BatchCosts>,
) -> (Amount, ConditionalLine) {
    if covered.is_empty() {
        return (written, line);
    }
    let (proportional, line) = uncovered(qty, covered, written, line);
    let cost = match (&covered.costs, by_batch) {
        // The average cost: the purchase price of the parts.
        (Some(costs), _) if costs.layers.is_none() => priced_cost(qty, covered, costs, written),
        // FIFO: the batches charged, at their purchase price when the mark has it.
        (Some(_) | None, Some(batches)) if !covered.taxed.is_empty() => {
            taxed_cost(qty, covered, written, batches)
        }
        (Some(_) | None, Some(_) | None) => proportional,
    };
    (cost, line)
}

/// The text of the entry of a correction on `at` that changes the VAT by `vat`.
fn correction_text(why: CoverWhy, at: Moment, vat: Amount) -> String {
    match why {
        CoverWhy::NoCredit => {
            "Зменшення податкових зобов'язань з ПДВ: товар, списаний понад залишок, покрито надходженням без податкового кредиту — компенсувати нічого (п. 198.5 ПКУ)".to_string()
        }
        CoverWhy::Pending => {
            "Зменшення податкових зобов'язань з ПДВ: товар, списаний понад залишок, покрито надходженням, ПН якого ще не зареєстровано, — права на податковий кредит ще немає; зобов'язання — у періоді кредиту за ПН (п. 198.5 ПКУ)".to_string()
        }
        CoverWhy::Registered => format!(
            "Податкові зобов'язання з ПДВ на товар, списаний понад залишок, — у періоді податкового кредиту за ПН постачальника {} (п. 198.5 ПКУ)",
            kernel::format_date_ua(at.date)
        ),
        CoverWhy::Mixed => {
            "Податкові зобов'язання з ПДВ на товар, списаний понад залишок: ПН надходження «Частково в оподатковуваних операціях» — база лише на частку оподатковуваних операцій (п. 198.5, 199.1 ПКУ)".to_string()
        }
        CoverWhy::Cost if vat.is_negative() => {
            "Зменшення податкових зобов'язань з ПДВ: товар, списаний понад залишок, надійшов дешевше (п. 189.1, 198.5 ПКУ)".to_string()
        }
        CoverWhy::Cost => {
            "Податкові зобов'язання з ПДВ на різницю собівартості товару, списаного понад залишок: ціну придбання визначило надходження (п. 189.1, 198.5 ПКУ)".to_string()
        }
    }
}

/// The text of the entry of the use in the document `number`, or of its part charged once the tax
/// invoice of the supplier was `registered`.
fn use_text(target: ConditionalTarget, number: &str, registered: Option<Date>) -> String {
    let what = match target {
        ConditionalTarget::Use(Use::NonBusiness) => {
            "на умовне постачання (п. 198.5 ПКУ)".to_string()
        }
        ConditionalTarget::Use(use_) => format!("за {}", use_.norm()),
        ConditionalTarget::FreeSupply(_) => "на безоплатне постачання (п. 188.1 ПКУ)".to_string(),
    };
    match registered {
        Some(date) => format!(
            "Податкові зобов'язання з ПДВ {what}, {number} — у періоді податкового кредиту за ПН постачальника {}",
            kernel::format_date_ua(date)
        ),
        None => format!("Податкові зобов'язання з ПДВ {what}, {number}"),
    }
}
