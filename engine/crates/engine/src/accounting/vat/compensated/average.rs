//! The parts of an item's stock under the weighted average cost ([`AverageParts`]).

use std::collections::BTreeMap;

use kernel::{Amount, Date, Id, Moment, MomentBound, Qty};
use serde_json::Value;

use crate::accounting::caps::Cap;
use crate::accounting::ports::{CompensatingTiming, PurchaseCredit, PurchaseTaxInvoices};
use crate::accounting::settlements::Side;
use crate::accounting::stock::register::StockRecord;
use crate::accounting::stock::vat_parts::{IssueKind, Pool, StockParts, Taken};
use crate::accounting::stock::{BATCH, COSTING, RETURN_OF, TRANSFER_TO, VatCreditPart};
use crate::accounting::vat::conditional::{
    ConditionalTarget, Covered, MixedPart, PartCosts, PendingPart, Use, mark_of,
};
use crate::accounting::vat::goods_vat::{GoodsVat, goods_vat, purchase_without_vat};
use crate::error::Result;
use crate::kinds::Item;
use crate::platform::document::CostingRequest;
use crate::platform::ledger::registers::{DimFilter, MovementQuery, StoredMovement};
use crate::posting::PostingReads;
use crate::posting::memo::{CallMemo, remember};
use crate::typed::{AnyDocRef, AnyItemRef, Ref};

/// The keys of what a receipt says for all its items, in the memo of a pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(transparent)]
struct IsPurchase(Id);
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(transparent)]
struct CreditOf(Id);

/// The parts of an item's stock in an organization under the weighted average cost. The stock keeps
/// no batches (НП(С)БО 9 п. 18, 19), so an untaxed use takes the goods bought with the credit,
/// without VAT, of ст. 199 and with the credit pending in the proportion they are in the stock on
/// its day, after the goods bought for an untaxed use, which go first. The parts are [`StockParts`]
/// of the core, replayed over the movements of `stock` of the item in all the warehouses of the
/// organization in their order («залишок номенклатури»: an internal transfer changes nothing), with
/// every issue, a taxed one too, taking its proportion.
#[derive(Default)]
pub(super) struct AverageParts {
    pub(super) parts: StockParts,
    /// The purchases with VAT whose goods are kept apart while their credit may be pending at a use
    /// ([`Pool::Pending`]), with the date their tax invoice was registered (`None` if not yet).
    pub(super) pending: Vec<(Id, Option<Date>)>,
    /// What the issues of a document took (a return by a customer brings it back).
    pub(super) issued: BTreeMap<Id, Taken>,
}

/// What a movement of `stock` of the item is for the parts ([`AverageParts`]), in replay order
/// within a document: its untaxed uses first (as the rows of the document see the stock at its
/// posting, [`DocParts`](super::DocParts)), then its receipts, then its other issues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum StepGroup {
    Use,
    Receipt,
    Issue,
}

/// The steps of the replay in order (moment, recorder, group, line): the step, its quantity and its
/// amount at cost ([`AverageParts`]).
type Steps = BTreeMap<(Moment, Id, StepGroup, i64), (Step, Qty, Amount)>;

/// One step of the replay ([`AverageParts`]).
#[derive(Debug, Clone)]
enum Step {
    /// A receipt by a purchase or otherwise ([`AverageParts::pools_of`]).
    Receive(ReceiptPools),
    /// A customer's return of goods from the document (the sale).
    GiveBack(Id),
    /// An issue; for a return to the supplier (its batch), it takes the goods of that purchase
    /// first.
    Issue(Option<Id>),
    /// A cost of a purchase entered afterwards (a movement of value only of its batch: «Додаткові
    /// витрати», a change of the price). It goes to the price of that purchase's credited goods
    /// when the cost itself was bought with the credit (`with_credit`, a provisional decision).
    Cost { batch: Id, with_credit: bool },
    /// The untaxed use of п. 198.5 ПКУ; `taxed` means at a taxed rate (its parts are reported).
    Use { taxed: bool },
}

/// The pools the goods of a receipt go to: those bought with VAT to `with_vat`, the rest to
/// [`Pool::NoVat`], in the proportion of `goods`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ReceiptPools {
    pub(super) goods: GoodsVat,
    pub(super) with_vat: Pool,
}

impl ReceiptPools {
    /// Not a purchase, or no VAT module: the rate of the card decides.
    fn credited() -> ReceiptPools {
        ReceiptPools {
            goods: GoodsVat::all_with_vat(),
            with_vat: Pool::Credited,
        }
    }

    /// `qty` units of the receipt and their cost, per pool.
    pub(super) fn split(&self, qty: Qty, cost: Amount) -> [(Pool, Qty, Amount); 2] {
        let (with, without) = self.goods.split(qty);
        let (cost_with, cost_without) = self.goods.split_cost(cost);
        [
            (self.with_vat, with, cost_with),
            (Pool::NoVat, without, cost_without),
        ]
    }
}

impl AverageParts {
    /// The parts of `item` of `org` before the document `except` at `at` (its own movements are
    /// left out, since a posting replaces them).
    pub(super) fn before(
        ctx: &dyn PostingReads,
        org: &Id,
        item: Ref<Item>,
        (at, except): (Moment, &Id),
    ) -> Result<AverageParts> {
        Self::replay(
            ctx,
            org,
            item,
            (Some(MomentBound::Before(at)), Some(AnyDocRef(*except))),
            None,
        )
    }

    /// The parts of `item` of `org` after all its movements through `bound`.
    pub(super) fn through(
        ctx: &dyn PostingReads,
        org: &Id,
        item: Ref<Item>,
        bound: MomentBound,
    ) -> Result<AverageParts> {
        Self::replay(ctx, org, item, (Some(bound), None), None)
    }

    /// The covered parts of every untaxed use of `item` of `org` at a taxed rate, keyed by recorder
    /// and line, as a replay over all the movements gives them now.
    pub(super) fn uses(
        ctx: &dyn PostingReads,
        org: &Id,
        item: Ref<Item>,
    ) -> Result<BTreeMap<(Id, i64), Covered>> {
        let mut out = BTreeMap::new();
        Self::replay(ctx, org, item, (None, None), Some(&mut out))?;
        Ok(out)
    }

    /// Replays the movements of `stock` of `item` through `through` without the recorder `except`;
    /// the covered parts of the untaxed uses at a taxed rate go into `uses`.
    fn replay(
        ctx: &dyn PostingReads,
        org: &Id,
        item: Ref<Item>,
        (through, except): (Option<MomentBound>, Option<AnyDocRef>),
        mut uses: Option<&mut BTreeMap<(Id, i64), Covered>>,
    ) -> Result<AverageParts> {
        // One pass: the credit of every purchase reads the share of ст. 199 of its invoice.
        let _memo = CallMemo::enter(ctx);
        let History {
            ctx,
            item: _,
            port: _,
            steps,
            pools,
            registrations,
        } = History::read(ctx, org, item, through, except)?;

        let mut state = AverageParts::default();
        for ((moment, recorder, _, line), (step, qty, amount)) in steps {
            state.settle(moment.date);
            match step {
                Step::Receive(to) => state.receive(to, qty, amount, &registrations),
                Step::Cost { batch, with_credit } => {
                    // A cost without the credit is no purchase with VAT.
                    if with_credit && let Some(to) = pools.get(&batch) {
                        state.add_cost(to, amount);
                    }
                }
                Step::GiveBack(sale) => state.give_back(&sale, qty, amount),
                Step::Issue(batch) => {
                    let to = batch.and_then(|b| pools.get(&b));
                    state.issue(recorder, to, qty);
                }
                Step::Use { taxed } => {
                    let taken = state.parts.issue(IssueKind::Untaxed, qty);
                    if taxed && let Some(out) = uses.as_mut() {
                        out.insert(
                            (recorder, line),
                            state.covered(ctx, org, &taken, moment.date)?,
                        );
                    }
                    state.remember(recorder, &taken);
                }
            }
            // A receipt whose tax invoice was registered by its own month is credited immediately.
            state.settle(moment.date);
        }
        Ok(state)
    }

    /// A receipt of `qty` for `amount` into the pools `to`. The goods of a purchase whose credit may
    /// be pending join the pending ones when they arrive.
    fn receive(
        &mut self,
        to: ReceiptPools,
        qty: Qty,
        amount: Amount,
        registrations: &BTreeMap<Id, Option<Date>>,
    ) {
        if let Pool::Pending(purchase) = to.with_vat
            && !self.pending.iter().any(|(x, _)| *x == purchase)
            && let Some(registered) = registrations.get(&purchase)
        {
            self.pending.push((purchase, *registered));
        }
        for (pool, qty, cost) in to.split(qty, amount) {
            self.parts.receive(pool, qty, cost);
        }
    }

    /// A cost with the credit joins the price of the credited goods of its purchase.
    fn add_cost(&mut self, purchase: &ReceiptPools, amount: Amount) {
        let pool = self.pool_now(purchase.with_vat);
        if pool.part() == VatCreditPart::Credited {
            self.parts
                .add_cost(pool, purchase.goods.split_even(amount).0);
        }
    }

    /// A return of `qty` by a customer brings back what the sale took. For what is not from the sale
    /// (more was returned than it took), the card decides, at its share of the return amount.
    fn give_back(&mut self, sale: &Id, qty: Qty, amount: Amount) {
        let Some(taken) = self.issued.get(sale) else {
            self.parts.receive(Pool::Credited, qty, amount);
            return;
        };
        let back = taken.scaled(qty);
        self.parts.give_back(&back);
        let extra = (qty - back.qty()).max_of(Qty::ZERO);
        self.parts
            .receive(Pool::Credited, extra, extra.share_of(qty, amount));
    }

    /// An issue of `qty` by `recorder`; a return to the supplier takes the goods of its `purchase`
    /// first.
    fn issue(&mut self, recorder: Id, purchase: Option<&ReceiptPools>, qty: Qty) {
        let kinds = match purchase {
            Some(to) => to
                .split(qty, Amount::ZERO)
                .map(|(pool, qty, _)| (IssueKind::Of(self.pool_now(pool)), qty)),
            None => [(IssueKind::Taxed, qty), (IssueKind::Taxed, Qty::ZERO)],
        };
        for (kind, qty) in kinds {
            let taken = self.parts.issue(kind, qty);
            self.remember(recorder, &taken);
        }
    }

    /// The pools that the goods of `item` in the receipt `recorder` go to ([`ReceiptPools`]). Those
    /// of a purchase bought with VAT: for an untaxed use (the compensated credit), of ст. 199, or
    /// kept apart while the credit may be pending, with the registration date of its tax invoice
    /// (`Some(None)`: not registered). Not a purchase, or no VAT module: [`Pool::Credited`].
    pub(super) fn pools_of(
        ctx: &dyn PostingReads,
        port: Option<&dyn PurchaseTaxInvoices>,
        recorder: &Id,
        item: Ref<Item>,
    ) -> Result<(ReceiptPools, Option<Option<Date>>)> {
        let is_purchase = remember(ctx, IsPurchase(*recorder), || {
            Ok(ctx.document_type_of(recorder)?.is_some_and(|doc_type| {
                ctx.app()
                    .document_has(&doc_type, Cap::Supply(Side::Supplier))
            }))
        })?;
        if !is_purchase {
            return Ok((ReceiptPools::credited(), None));
        }
        let goods = goods_vat(ctx, recorder, item)?;
        let to = |with_vat: Pool| ReceiptPools { goods, with_vat };
        if goods.is_without_vat() {
            return Ok((to(Pool::NoVat), None));
        }
        let Some(port) = port else {
            return Ok((to(Pool::Credited), None));
        };
        let credit = remember(ctx, CreditOf(*recorder), || {
            port.purchase_credit(ctx, recorder)
        })?;
        Ok(match credit {
            PurchaseCredit::Compensated => (to(Pool::Untaxed), None),
            PurchaseCredit::Mixed {
                invoice,
                taxable_share,
            } => (to(Pool::Mixed(invoice, taxable_share)), None),
            PurchaseCredit::None => (to(Pool::Pending(*recorder)), Some(None)),
            PurchaseCredit::Registered { registered } => {
                (to(Pool::Pending(*recorder)), Some(Some(registered)))
            }
        })
    }

    /// Moves into the credited part the goods of the purchases whose tax invoice was registered by
    /// the month of `on`: their credit exists for a use from that month.
    fn settle(&mut self, on: Date) {
        use chrono::Datelike;
        let parts = &mut self.parts;
        self.pending
            .retain(|(purchase, registered)| match registered {
                Some(r) if (r.year(), r.month()) <= (on.year(), on.month()) => {
                    parts.settle(Pool::Pending(*purchase), Pool::Credited);
                    false
                }
                Some(_) | None => true,
            });
    }

    /// The pool that the goods received into `pool` are in now: the own pool of a purchase while its
    /// credit may be pending, [`Pool::Credited`] once settled.
    fn pool_now(&self, pool: Pool) -> Pool {
        match pool {
            Pool::Pending(p) if !self.pending.iter().any(|(x, _)| *x == p) => Pool::Credited,
            Pool::Pending(_) | Pool::Credited | Pool::NoVat | Pool::Untaxed | Pool::Mixed(..) => {
                pool
            }
        }
    }

    /// What an untaxed use of `qty` on `on` by a row of a document being posted takes.
    pub(super) fn untaxed_use(&mut self, qty: Qty, on: Date) -> Taken {
        self.settle(on);
        self.parts.issue(IssueKind::Untaxed, qty)
    }

    fn remember(&mut self, recorder: Id, taken: &Taken) {
        let e = self.issued.entry(recorder).or_default();
        for g in &taken.pools {
            match e.pools.iter_mut().find(|x| x.pool == g.pool) {
                Some(x) => {
                    x.qty += g.qty;
                    x.cost += g.cost;
                }
                None => e.pools.push(*g),
            }
        }
        e.short += taken.short;
    }

    /// The covered parts of an untaxed use on `on` that took `taken`: the goods bought for an
    /// untaxed use, without VAT, of ст. 199 and, under `CREDIT_RIGHT` of
    /// `vat.compensatingLiabilityTiming`, those whose credit is pending. The credited goods and the
    /// units beyond the stock charge the liabilities.
    pub(super) fn covered(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        taken: &Taken,
        on: Date,
    ) -> Result<Covered> {
        let timing = match ctx.port::<dyn PurchaseTaxInvoices>() {
            Some(p) => p.compensating_timing(ctx, org, on)?,
            None => CompensatingTiming::UseDate,
        };
        Ok(self.covered_by(taken, timing))
    }

    /// [`AverageParts::covered`] under the option `timing`.
    pub(super) fn covered_by(&self, taken: &Taken, timing: CompensatingTiming) -> Covered {
        let mut out = Covered::NONE;
        // The purchase price of the parts (п. 189.1 ПКУ).
        let mut costs = PartCosts::default();
        for g in &taken.pools {
            match g.pool {
                Pool::Untaxed => out.compensated += g.qty,
                Pool::NoVat => out.without_vat += g.qty,
                Pool::Mixed(invoice, taxable_share) => {
                    out.mixed.push(MixedPart {
                        invoice,
                        qty: g.qty,
                        taxable_share,
                    });
                    costs.mixed.push((invoice, g.cost));
                }
                Pool::Pending(purchase) if timing == CompensatingTiming::CreditRight => {
                    out.pending.push(PendingPart {
                        purchase,
                        qty: g.qty,
                        credit: self
                            .pending
                            .iter()
                            .find(|(p, _)| *p == purchase)
                            .and_then(|(_, r)| *r),
                    });
                    costs.pending.push((purchase, g.cost));
                }
                Pool::Pending(_) | Pool::Credited => {
                    costs.charged_qty += g.qty;
                    costs.charged += g.cost;
                }
            }
        }
        out.costs = Some(costs);
        out
    }
}

/// The movements of `stock` of an item as the steps of the replay.
struct History<'a> {
    ctx: &'a dyn PostingReads,
    item: Ref<Item>,
    port: Option<&'a dyn PurchaseTaxInvoices>,
    steps: Steps,
    /// The pools of the goods of every receipt by its own batch.
    pools: BTreeMap<Id, ReceiptPools>,
    /// The registration of the tax invoice of a purchase kept apart ([`Pool::Pending`]).
    registrations: BTreeMap<Id, Option<Date>>,
}

impl<'a> History<'a> {
    fn read(
        ctx: &'a dyn PostingReads,
        org: &Id,
        item: Ref<Item>,
        through: Option<MomentBound>,
        except: Option<AnyDocRef>,
    ) -> Result<Self> {
        let mut requests: BTreeMap<(Id, i64), CostingRequest> = BTreeMap::new();
        for r in ctx.costing_requests(org, None, Some(AnyItemRef(item.id())), None)? {
            if r.request.register == StockRecord::CODE && Some(AnyDocRef(r.recorder_id)) != except {
                requests.insert((r.recorder_id, r.request.line_no), r.request);
            }
        }

        let mut query = MovementQuery::new(StockRecord::CODE, *org)
            .filter(DimFilter::new().eq(StockRecord::F.item.name(), item.id()));
        if let Some(bound) = through {
            query = query.through(bound);
        }
        if let Some(AnyDocRef(recorder)) = except {
            query = query.exclude_recorder(recorder);
        }

        let mut out = History {
            ctx,
            item,
            port: ctx.port::<dyn PurchaseTaxInvoices>(),
            steps: BTreeMap::new(),
            pools: BTreeMap::new(),
            registrations: BTreeMap::new(),
        };
        for m in ctx.movements(&query)? {
            out.add(&m, requests.get(&(m.recorder_id, m.line_no)))?;
        }
        Ok(out)
    }

    fn add(&mut self, m: &StoredMovement, request: Option<&CostingRequest>) -> Result<()> {
        let qty = m.row.qty(StockRecord::F.qty.name())?;
        // The amount at cost of a receipt: the purchase price of its goods.
        let amount = m.row.amount(StockRecord::F.amount.name())?;
        if qty.is_zero() {
            return self.add_value(m, amount);
        }
        // An internal transfer leaves the stock of the organization unchanged.
        if m.source == COSTING && attr_of(request, TRANSFER_TO).is_some() {
            return Ok(());
        }

        let (group, step) = if m.sign > 0 {
            (StepGroup::Receipt, self.receipt_step(m, request)?)
        } else {
            issue_step(m, request)?
        };
        let (_, step_qty, step_amount) = self
            .steps
            .entry((m.moment, m.recorder_id, group, m.line_no))
            .or_insert((step, Qty::ZERO, Amount::ZERO));
        *step_qty += qty;
        *step_amount += amount;
        Ok(())
    }

    /// Adds a value-only movement of a purchase's batch by another document (not the costing, whose
    /// corrections of the written-off cost change no purchase price).
    fn add_value(&mut self, m: &StoredMovement, amount: Amount) -> Result<()> {
        let Some(batch) = m.row.dim(StockRecord::F.batch.name()) else {
            return Ok(());
        };
        let batch = Id::parse(batch)?;
        if batch == m.recorder_id || m.source == COSTING || amount.is_zero() {
            return Ok(());
        }

        let with_credit = !purchase_without_vat(self.ctx, &m.recorder_id)?;
        let (_, _, step_amount) = self
            .steps
            .entry((m.moment, m.recorder_id, StepGroup::Receipt, m.line_no))
            .or_insert((Step::Cost { batch, with_credit }, Qty::ZERO, Amount::ZERO));
        *step_amount += if m.sign < 0 { -amount } else { amount };
        Ok(())
    }

    fn receipt_step(
        &mut self,
        m: &StoredMovement,
        request: Option<&CostingRequest>,
    ) -> Result<Step> {
        let costing = m.source == COSTING;
        let own_batch = m
            .row
            .dim(StockRecord::F.batch.name())
            .is_some_and(|b| b == m.recorder_id.to_string());
        let sale = id_attr_of(request, RETURN_OF)?;
        Ok(match sale {
            Some(sale) if costing => Step::GiveBack(sale),
            Some(_) | None if own_batch && !costing => {
                Step::Receive(self.pools_of_receipt(m.recorder_id)?)
            }
            // An opening balance, a surplus, a production: the rate of the card decides.
            Some(_) | None => Step::Receive(ReceiptPools::credited()),
        })
    }

    /// The pools of the receipt `recorder`, read once.
    fn pools_of_receipt(&mut self, recorder: Id) -> Result<ReceiptPools> {
        if let Some(pools) = self.pools.get(&recorder) {
            return Ok(*pools);
        }
        let (pools, pending) = AverageParts::pools_of(self.ctx, self.port, &recorder, self.item)?;
        if let Some(registered) = pending {
            self.registrations.insert(recorder, registered);
        }
        self.pools.insert(recorder, pools);
        Ok(pools)
    }
}

fn issue_step(m: &StoredMovement, request: Option<&CostingRequest>) -> Result<(StepGroup, Step)> {
    let mark = match request {
        Some(r) => mark_of(r)?,
        None => None,
    };
    let use_at_taxed_rate = mark.and_then(|mark| match mark.target {
        ConditionalTarget::Use(Use::Exempt | Use::NotObject) => Some(mark.line.rate.is_taxed()),
        ConditionalTarget::Use(Use::NonBusiness) | ConditionalTarget::FreeSupply(_) => None,
    });
    if let Some(taxed) = use_at_taxed_rate
        && m.source == COSTING
    {
        return Ok((StepGroup::Use, Step::Use { taxed }));
    }

    // A return to the supplier takes the goods of its purchase first.
    let batch = id_attr_of(request, BATCH)?;
    Ok((StepGroup::Issue, Step::Issue(batch)))
}

/// The id that the attribute `key` of the costing request of a movement holds; a damaged one is an
/// error, not a request without it.
fn id_attr_of(request: Option<&CostingRequest>, key: &str) -> Result<Option<Id>> {
    Ok(match attr_of(request, key).and_then(Value::as_str) {
        Some(id) => Some(Id::parse(id)?),
        None => None,
    })
}

/// The attribute `key` of the costing request of a movement.
fn attr_of<'r>(request: Option<&'r CostingRequest>, key: &str) -> Option<&'r Value> {
    request
        .and_then(|r| r.attrs.as_ref())
        .and_then(|a| a.get(key))
}
