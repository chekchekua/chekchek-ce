//! The calculator `fop.goods_expense`: the cost of goods in the expenses of an entrepreneur on the
//! general system. Goods are an expense when they are paid for and sold (the buyer's money
//! received) or used: графа 6 of the form of Порядок № 261 holds «вартість придбаних
//! товарно-матеріальних цінностей, що реалізовані/використані у виробництві». It follows the
//! register `fop.goods_cost` by pools ([`crate::domain::goods_expense`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::attrs::Attr;
use module_sdk_ledger::typed::RegisterRecord;

use super::supplier_expense::{former_rule_through, past_through};
use crate::domain::goods_expense::{Change, Payments, PoolState};
use crate::model::policy::{FopPolicy, PastGoodsPayments};
use crate::model::status::{Timeline, org_kind};
use crate::queries::customer_deals::general_on;
use crate::queries::goods_cost::{CostRow, every_item, items_of, rows_through};
use crate::queries::goods_movements::Pool;
use crate::registers::EXPENSE;
use crate::registers::fop_expense::{ExpenseKind, ExpenseRecord};
use crate::registers::goods_cost::GoodsCostRecord;

/// Code (and `source`) of the calculator.
pub const CALC: &str = "fop.goods_expense";

/// The goods an expense is of: the receipt, or the item at the average cost.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExpensedGoods {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<Id>,
}

impl Attr for ExpensedGoods {
    const KEY: &'static str = "expensedGoods";
}

impl ExpensedGoods {
    fn of(pool: Pool) -> Self {
        match pool {
            Pool::Batch(receipt) => ExpensedGoods {
                receipt: Some(receipt),
                item: None,
            },
            Pool::Item(item) => ExpensedGoods {
                receipt: None,
                item: Some(item),
            },
        }
    }
}

/// The calculator.
pub struct GoodsExpenseCalculator;

impl Calculator for GoodsExpenseCalculator {
    fn code(&self) -> &str {
        CALC
    }

    fn label(&self) -> Option<&str> {
        Some("Витрати ФОП: оплачені й продані товари")
    }

    fn watches(&self) -> &[&str] {
        &[GoodsCostRecord::CODE]
    }

    fn after(&self) -> &[&'static str] {
        &[super::goods_cost::CALC]
    }

    fn reads(&self) -> module_sdk_ledger::Reads {
        module_sdk_ledger::Reads {
            info: &[
                "accounting_policy",
                "fop.tax_status",
                module_sdk_ledger::rule_start::RULE_START,
            ],
            cards: &["contract", "item", "organization"],
            posted_cards: &["currency", "fixed_asset"],
            ..module_sdk_ledger::Reads::NOTHING
        }
    }

    fn writes(&self) -> Writes {
        Writes {
            registers: &[ExpenseRecord::CODE],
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
        if org_kind(&tx.read(), org)? == OrgKind::Legal {
            return Ok(());
        }
        let timeline = Timeline::load(&tx.read(), org)?;
        let mut pools = BTreeSet::new();
        for key in keys {
            let batch = module_sdk_ledger::stored_id(key.dim(0), "вимір «Надходження»")?;
            let item = module_sdk_ledger::stored_id(key.dim(1), "вимір «Номенклатура»")?;
            pools.extend(batch.map(Pool::Batch).or(item.map(Pool::Item)));
        }
        delete_rows(tx, org, from, &pools)?;
        if !timeline.ever_general() {
            return Ok(());
        }
        let books = Books::of(&tx.read(), org, &timeline)?;
        for pool in pools {
            for (row, expense) in books.expenses(&tx.read(), pool)? {
                if row.moment < from || books.former(row.moment.date) {
                    continue;
                }
                tx.insert_movement(
                    &row.at.recorder().at(row.moment),
                    &record(pool, expense).line(row.at.line_no),
                )?;
            }
        }
        Ok(())
    }
}

fn delete_rows(
    tx: &mut DerivedTx<'_, '_>,
    org: &Id,
    from: Moment,
    pools: &BTreeSet<Pool>,
) -> Result<()> {
    let of: Vec<ExpensedGoods> = pools.iter().map(|p| ExpensedGoods::of(*p)).collect();
    let q = MovementQuery::new(EXPENSE, *org)
        .filter(DimFilter::new().dim(ExpenseRecord::F.kind, &ExpenseKind::GoodsSold))
        .after(MomentBound::Before(from))
        .source(CALC);
    for m in tx.movements(&q)? {
        if m.attr::<ExpensedGoods>()?.is_some_and(|g| of.contains(&g)) {
            tx.delete_movements(&m.recorder_id, Some(m.line_no))?;
        }
    }
    Ok(())
}

fn record(pool: Pool, amount: Amount) -> RegMovement {
    ExpenseRecord {
        kind: ExpenseKind::GoodsSold,
        counterparty: None,
        employee: None,
        tax: None,
        amount,
        gross: amount,
        vat: Amount::ZERO,
        asset: None,
    }
    .receipt()
    .with(&ExpensedGoods::of(pool))
}

/// The payments to the suppliers by the document of an expense and its goods.
pub struct Confirmations(HashMap<(Id, Pool), Vec<Id>>);

impl Confirmations {
    /// The payments that confirm the expense `m`; empty for an expense that is not of goods.
    pub fn of(&self, m: &StoredMovement) -> Result<&[Id]> {
        let pool = m
            .attr::<ExpensedGoods>()?
            .and_then(|g| g.receipt.map(Pool::Batch).or(g.item.map(Pool::Item)));
        Ok(
            match pool.and_then(|pool| self.0.get(&(m.recorder_id, pool))) {
                Some(payments) => payments,
                None => &[],
            },
        )
    }
}

/// What the books of the organization say of the goods paid for before the rule.
pub struct Books<'a> {
    org: &'a Id,
    pub timeline: &'a Timeline,
    /// The last day of the former rule, by which every payment was an expense.
    former: Option<Date>,
}

impl<'a> Books<'a> {
    pub fn of(ctx: &ReadCtx<'_>, org: &'a Id, timeline: &'a Timeline) -> Result<Self> {
        Ok(Books {
            org,
            timeline,
            former: former_rule_through(ctx, org)?,
        })
    }

    fn former(&self, date: Date) -> bool {
        self.former.is_some_and(|last| date <= last)
    }

    /// The last day of the years that are over by the former rule: they are corrected by a
    /// clarifying return only.
    pub fn past_through(&self) -> Option<Date> {
        self.former.map(past_through)
    }

    /// Whether the payment of the day is in the expenses of a year that is over.
    fn past(&self, paid_on: Date) -> bool {
        self.past_through().is_some_and(|last| paid_on <= last)
            && general_on(self.timeline, paid_on)
    }

    /// The changes of every pool through the day `last` in time order.
    pub fn all(&self, ctx: &ReadCtx<'_>, last: Date) -> Result<Vec<CostRow>> {
        let mut out = Vec::new();
        if let Some(former) = self.former {
            let items: Vec<Id> = every_item(ctx, self.org)?.into_iter().collect();
            out = rows_through(ctx, self.org, self.timeline, &items, former.min(last))?;
        }
        let of = DimFilter::new();
        out.extend(self.stored(ctx, of, Some(MomentBound::end_of_day(last)))?);
        Ok(out)
    }

    /// The rows of the register in time order.
    fn stored(
        &self,
        ctx: &ReadCtx<'_>,
        of: DimFilter,
        through: Option<MomentBound>,
    ) -> Result<Vec<CostRow>> {
        let mut q = MovementQuery::new(GoodsCostRecord::CODE, *self.org).filter(of);
        if let Some(through) = through {
            q = q.through(through);
        }
        let mut out = Vec::new();
        for m in ctx.movements(&q)? {
            out.push(CostRow::stored(m)?);
        }
        out.sort_by_key(|r| (r.order(), r.at.recorder_id, r.at.line_no));
        Ok(out)
    }

    /// The changes of the pool in time order.
    fn rows(&self, ctx: &ReadCtx<'_>, pool: Pool) -> Result<Vec<CostRow>> {
        let f = GoodsCostRecord::F;
        let mut out = Vec::new();
        if let Some(last) = self.former {
            let items = items_of(ctx, self.org, pool)?;
            out = rows_through(ctx, self.org, self.timeline, &items, last)?;
            out.retain(|r| r.lot.pool() == pool);
        }
        let of = match pool {
            Pool::Batch(batch) => DimFilter::new().eq(f.batch.name(), batch),
            Pool::Item(item) => DimFilter::new()
                .eq(f.item.name(), item)
                .is_null(f.batch.name()),
        };
        out.extend(self.stored(ctx, of, None)?);
        Ok(out)
    }

    /// The expenses of the pool: the row that made each and its amount.
    fn expenses(&self, ctx: &ReadCtx<'_>, pool: Pool) -> Result<Vec<(CostRow, Amount)>> {
        let rows = self.rows(ctx, pool)?;
        let corrected = self.corrected_from(ctx, &rows)?;
        let mut state = PoolState::default();
        let mut out = Vec::new();
        for row in rows {
            let amount = self.apply(&mut state, &row, corrected);
            if !amount.is_zero() && general_on(self.timeline, row.moment.date) {
                out.push((row, amount));
            }
        }
        Ok(out)
    }

    /// The payments to the suppliers that confirm the expenses booked through the day `last`:
    /// графа 5 of the form of Порядок № 261 names the document «що засвідчує факт оплати». By the
    /// document that gave the expense and its goods; the goods of the opening balances are
    /// confirmed by those.
    pub fn confirmed_by(&self, ctx: &ReadCtx<'_>, last: Date) -> Result<Confirmations> {
        let mut pools: BTreeMap<Pool, (PoolState, Payments)> = BTreeMap::new();
        let mut out = HashMap::new();
        for row in self.all(ctx, last)? {
            let pool = row.lot.pool();
            let (state, payments) = pools.entry(pool).or_default();
            let before = state.covered();
            let change = row.change(|_| false);
            let _as_booked = state.apply(change);
            let after = state.covered();

            let taken_out = payments.between(before, after);
            if let Change::Paid { amount, .. } = change {
                let document = match row.paid_by {
                    Some(payment) => payment,
                    None => row.at.recorder_id,
                };
                payments.add(document, amount);
            }
            let of: &mut Vec<Id> = out.entry((row.at.recorder_id, pool)).or_default();
            let put_in = payments.between(before, after);
            for document in if after < before { taken_out } else { put_in } {
                if !of.contains(&document) {
                    of.push(document);
                }
            }
        }
        Ok(Confirmations(out))
    }

    /// Applies the row to the state of its pool and returns what it adds to the expenses. What the
    /// correction of the past years itself adds is a record of the closing step
    /// (`closing::goods_payments`), not of the row.
    pub fn apply(&self, state: &mut PoolState, row: &CostRow, corrected: Option<Date>) -> Amount {
        if corrected.is_some_and(|day| row.moment.date >= day) {
            let _of_the_closing_step = state.correct_past();
        }
        let expense = state.apply(row.change(|paid_on| self.past(paid_on)));
        if self
            .past_through()
            .is_some_and(|last| row.moment.date <= last)
        {
            state.end_past();
        }
        expense
    }

    /// Whether the policy of the month says that the past years are corrected by clarifying
    /// returns.
    pub fn corrected_in(&self, ctx: &ReadCtx<'_>, month: Period) -> Result<bool> {
        Ok(
            FopPolicy::of(ctx, self.org, month.last_day())?.past_goods_payments
                == PastGoodsPayments::Corrected,
        )
    }

    /// The first day of the first month of the rows whose policy says so
    /// ([`Books::corrected_in`]), or the first day of the rule in force in that month.
    fn corrected_from(&self, ctx: &ReadCtx<'_>, rows: &[CostRow]) -> Result<Option<Date>> {
        let paid_past = rows
            .iter()
            .any(|r| r.paid_on.is_some_and(|paid_on| self.past(paid_on)));
        if !paid_past {
            return Ok(None);
        }
        for row in rows {
            let month = Period::of(row.moment.date);
            if !self.former(row.moment.date) && self.corrected_in(ctx, month)? {
                let rule = self.former.map(dates::next_day);
                return Ok(rule.max(Some(month.first_day())));
            }
        }
        Ok(None)
    }
}
