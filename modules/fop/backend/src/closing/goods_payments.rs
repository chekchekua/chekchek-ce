//! The part of the step `fop.lease_depreciation` for the goods of an entrepreneur on the general
//! system. Goods are an expense when paid for and sold or used (графа 6 of the form of Порядок
//! № 261), and a release before this one booked every payment for them at once. The program does
//! not change a closed month: the first open month of the same year gets one new record that takes
//! the unsold goods out («Внесення виправлень здійснюється шляхом створення нового запису»,
//! Порядок № 261 розд. I п. 3), and a year that is over — the warning with the sum (п. 50.1 ПКУ).

use std::collections::{BTreeMap, HashSet};

use module_sdk_ledger::format;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::RULE_START;
use module_sdk_ledger::stock::valued_registers;
use module_sdk_ledger::typed::{Ref, RegisterRecord};

use super::asset_payments::Month;
use super::fop_lease_depreciation::correcting;
use super::method_change;
use crate::calculators::goods_expense::Books;
use crate::calculators::supplier_expense::former_rule_through;
use crate::domain::goods_expense::{Change, PoolState};
use crate::model::changed_rules::SUPPLIER_PAYMENTS;
use crate::queries::customer_deals::general_on;
use crate::queries::goods_cost::CostRow;
use crate::queries::goods_movements::{Fate, Goods, Pool, recorders_of_item};
use crate::queries::supplier_deals::deals_of;
use crate::registers::fop_expense::{ExpenseKind, ExpenseRecord};
use crate::rules::notices::FopNotice;

/// What the payments of the month say of the goods ([`super::asset_payments`]).
#[derive(Default)]
pub(super) struct PaidGoods {
    /// Expenses of the closed months of the year by the former rule, without VAT.
    pub former: Amount,
    /// The part of `former` paid before this month.
    pub former_before: Amount,
    /// Paid for goods that a shop keeps at sale prices.
    pub of_shop: Amount,
}

/// Adds the correction of the closed months and the warnings of the month.
pub(super) fn add(
    ctx: &ReadCtx<'_>,
    org: &Id,
    month: &Month<'_>,
    paid: &PaidGoods,
    out: &mut StepOutcome,
) -> Result<()> {
    let books = Books::of(ctx, org, month.timeline)?;
    let name = month.period.label_ua();
    // The former rule may end inside the month (the date that forbids changes): what is of the days
    // of the month is a record of its own.
    let before = month.period.prev().last_day();
    let (sold, sold_before) = match month.first_after_former() {
        Some(last) => {
            let start = month.period.year_start().first_day();
            let sold_before = sold_in(ctx, &books, (start, before))?;
            (sold_in(ctx, &books, (start, last))?, sold_before)
        }
        None => (Amount::ZERO, Amount::ZERO),
    };
    let mut add = |of_before: Amount, whole: Amount| {
        for (amount, day) in [
            (of_before, before),
            (whole - of_before, month.period.first_day()),
        ] {
            if !amount.is_zero() {
                let record = correcting(record(amount), day, month.period);
                out.movements.movement(record);
            }
        }
    };
    let freed = freed(ctx, &books, month)?;
    if let Some(freed) = &freed {
        add(freed.before, freed.sum);
    }
    let correction = sold - paid.former;
    add(sold_before - paid.former_before, correction);
    if let Some(freed) = freed {
        let until = dates::next_day(freed.through);
        out.diagnostics
            .push(added(month.period, freed.sum, until).into());
    }
    if !correction.is_zero() {
        out.diagnostics
            .push(corrected(&name, paid.former, sold).into());
    }
    if month.first_after_former().is_some() && !books.corrected_in(ctx, month.period)? {
        out.diagnostics
            .extend(past_year(ctx, &books)?.map(Into::into));
    }

    let unpaid = method_change::unpaid(ctx, org, month.timeline, month.period)?;
    out.diagnostics.extend(unpaid.into_iter().map(Into::into));

    let end = month.period.last_day();
    out.diagnostics
        .extend(recalculated(ctx, org, &books, month.period)?.map(Into::into));
    if month.period.month() == 12 {
        out.diagnostics
            .extend(sold_unpaid(ctx, org, &books, end)?.map(Into::into));
    }

    let shop = paid.of_shop + to_shop(ctx, org, month.period)?;
    if shop.is_positive() {
        out.diagnostics.push(
            Notice::new(
                FopNotice::ShopGoodsNotExpense,
                format!(
                    "{name}: товари магазину за продажними цінами на {} грн до витрат не включено",
                    format::amount(shop)
                ),
            )
            .into(),
        );
    }
    Ok(())
}

fn record(amount: Amount) -> RegMovement {
    ExpenseRecord {
        kind: ExpenseKind::GoodsCorrection,
        counterparty: None,
        employee: None,
        tax: None,
        amount,
        gross: amount,
        vat: Amount::ZERO,
        asset: None,
    }
    .receipt()
}

fn corrected(month: &str, paid: Amount, sold: Amount) -> Notice {
    if sold > paid {
        // The goods paid for before the program were sold in the closed months.
        return Notice::new(
            FopNotice::GoodsPaymentCorrected,
            format!(
                "{month}: до витрат року додано {} грн — вартість проданого в закритих місяцях товару {} грн більша за оплату товарів, яку включила попередня версія програми, {} грн",
                format::amount(sold - paid),
                format::amount(sold),
                format::amount(paid)
            ),
        );
    }
    Notice::new(
        FopNotice::GoodsPaymentCorrected,
        format!(
            "{month}: з витрат року вилучено {} грн — оплачений, але не проданий товар. Попередня версія програми включила до витрат закритих місяців усю оплату товарів {} грн, а продано й використано з них на {} грн. Авансові платежі ПДФО й військового збору за минулі квартали цього року могли бути занижені",
            format::amount(paid - sold),
            format::amount(paid),
            format::amount(sold)
        ),
    )
}

type Pools = BTreeMap<Pool, Vec<CostRow>>;

/// The rows of every pool through the day `last`, in time order.
fn pools(ctx: &ReadCtx<'_>, books: &Books<'_>, last: Date) -> Result<Pools> {
    let mut out: Pools = BTreeMap::new();
    for row in books.all(ctx, last)? {
        out.entry(row.lot.pool()).or_default().push(row);
    }
    Ok(out)
}

/// The state of the pool on the day `last`, and what its expenses of the days `from` … `last` are.
fn state(books: &Books<'_>, rows: &[CostRow], (from, last): (Date, Date)) -> (PoolState, Amount) {
    let mut state = PoolState::default();
    let mut expense = Amount::ZERO;
    for row in rows.iter().filter(|r| r.moment.date <= last) {
        let amount = books.apply(&mut state, row, None);
        if row.moment.date >= from && general_on(books.timeline, row.moment.date) {
            expense += amount;
        }
    }
    (state, expense)
}

/// The expenses of the goods sold and used in the days, by the rule in force.
fn sold_in(ctx: &ReadCtx<'_>, books: &Books<'_>, days: (Date, Date)) -> Result<Amount> {
    Ok(pools(ctx, books, days.1)?
        .values()
        .map(|rows| state(books, rows, days).1)
        .sum())
}

/// What of the expenses of the goods of the days is paid by the money of the days of the single tax
/// of the same year. The money covers the goods sold first, the earlier payments before the later.
pub(super) fn sold_of_single(
    ctx: &ReadCtx<'_>,
    books: &Books<'_>,
    (from, last): (Date, Date),
) -> Result<Amount> {
    let mut sum = Amount::ZERO;
    for rows in pools(ctx, books, last)?.values() {
        let mut state = PoolState::default();
        // Paid before the year, and on the single tax in it.
        let (mut earlier, mut single) = (Amount::ZERO, Amount::ZERO);
        let mut covered = Amount::ZERO;
        for row in rows.iter().filter(|r| r.moment.date <= last) {
            let change = row.change(|_| false);
            if let Change::Paid { amount, .. } = change {
                match row.paid_on {
                    Some(day) if day >= from => {
                        if books.timeline.taxed_single_on(day) {
                            single += amount;
                        }
                    }
                    _ => earlier += amount,
                }
            }
            let _of_the_pool = state.apply(change);
            let of_single = (state.covered() - earlier)
                .max_of(Amount::ZERO)
                .min_of(single);
            if row.moment.date >= from && general_on(books.timeline, row.moment.date) {
                sum += of_single - covered;
            }
            covered = of_single;
        }
    }
    Ok(sum)
}

/// The goods in the expenses of the years that are over, not sold by their end.
fn past_year(ctx: &ReadCtx<'_>, books: &Books<'_>) -> Result<Option<Notice>> {
    let Some(last) = books.past_through() else {
        return Ok(None);
    };
    let unsold: Amount = pools(ctx, books, last)?
        .values()
        .map(|rows| state(books, rows, (last, last)).0.past_unsold())
        .sum();
    Ok(unsold.is_positive().then(|| {
        Notice::new(
            FopNotice::GoodsPaymentPastYear,
            format!(
                "Витрати минулих років містять оплату товарів, не проданих на {}: {} грн. Програма їх не змінила і вдруге у витрати не включить",
                module_sdk_ledger::kernel::format_date_ua(last),
                format::amount(unsold)
            ),
        )
    }))
}

/// The goods of the past years freed by the clarifying returns.
struct Freed {
    sum: Amount,
    /// The part sold before this month.
    before: Amount,
    /// The last day of the sales.
    through: Date,
}

/// The goods that the past years held and that were sold since: an expense of this year from the
/// month in which the policy says that those years are corrected by clarifying returns.
fn freed(ctx: &ReadCtx<'_>, books: &Books<'_>, month: &Month<'_>) -> Result<Option<Freed>> {
    let Some(past) = books.past_through() else {
        return Ok(None);
    };
    let before = month.period.prev();
    let (since, day) = match month.first_after_former() {
        Some(last) => (true, last.max(before.last_day())),
        None => (!books.corrected_in(ctx, before)?, before.last_day()),
    };
    if !since || !books.corrected_in(ctx, month.period)? || day <= past {
        return Ok(None);
    }
    let of = |day: Date| -> Result<Amount> {
        Ok(pools(ctx, books, day)?
            .values()
            .map(|rows| state(books, rows, (day, day)).0.correct_past())
            .sum())
    };
    let sum = of(day)?;
    Ok(sum.is_positive().then_some(Freed {
        sum,
        before: of(before.last_day())?,
        through: day,
    }))
}

fn added(month: Period, sold: Amount, until: Date) -> Notice {
    Notice::new(
        FopNotice::PastGoodsExpensed,
        format!(
            "{}: до витрат року додано {} грн — вартість товару, оплаченого в минулих роках і проданого цього року до {}: минулі роки виправлено уточнюючими деклараціями",
            month.label_ua(),
            format::amount(sold),
            module_sdk_ledger::kernel::format_date_ua(until)
        ),
    )
}

/// The database of an earlier release without a closed month: the expenses are counted anew.
fn recalculated(
    ctx: &ReadCtx<'_>,
    org: &Id,
    books: &Books<'_>,
    period: Period,
) -> Result<Option<Notice>> {
    // The first movement of the books may be the opening balance of the last day of a month.
    let started = ctx
        .info_history(RULE_START, Some(org), &[SUPPLIER_PAYMENTS.code])?
        .iter()
        .any(|r| Period::of(dates::next_day(r.period)).year() == period.year());
    if !started || former_rule_through(ctx, org)?.is_some() {
        return Ok(None);
    }
    let end = period.last_day();
    let (mut paid, mut expense) = (Amount::ZERO, Amount::ZERO);
    for rows in pools(ctx, books, end)?.values() {
        let (state, of_pool) = state(books, rows, (Date::MIN, end));
        paid += state.paid();
        expense += of_pool;
    }
    Ok((paid > expense).then(|| {
        Notice::new(
            FopNotice::GoodsExpensesRecalculated,
            format!(
                "{}: оплачено товарів на {} грн, до витрат увійшло {} грн — вартість проданого й використаного. Решта стане витратою, коли товар буде продано",
                period.label_ua(),
                format::amount(paid),
                format::amount(expense)
            ),
        )
    }))
}

/// The goods sold and paid for by the buyers, but not paid for to the supplier, at the end of the
/// year.
fn sold_unpaid(
    ctx: &ReadCtx<'_>,
    org: &Id,
    books: &Books<'_>,
    end: Date,
) -> Result<Option<Notice>> {
    let mut unpaid = Amount::ZERO;
    for (pool, rows) in pools(ctx, books, end)? {
        let of_pool = state(books, &rows, (end, end)).0.unpaid();
        if of_pool.is_positive() && purchased(ctx, org, pool)? {
            unpaid += of_pool;
        }
    }
    Ok(unpaid.is_positive().then(|| {
        Notice::new(
            FopNotice::GoodsSoldUnpaid,
            format!(
                "На {} продано, але постачальникам не оплачено товарів на {} грн: у витратах року їх немає",
                module_sdk_ledger::kernel::format_date_ua(end),
                format::amount(unpaid)
            ),
        )
    }))
}

/// Whether the goods of the pool came from a supplier (the own products have no payment).
fn purchased(ctx: &ReadCtx<'_>, org: &Id, pool: Pool) -> Result<bool> {
    let recorders = match pool {
        Pool::Batch(receipt) => vec![receipt],
        Pool::Item(item) => recorders_of_item(ctx, org, Ref::new(item), None, None)?,
    };
    for recorder in recorders {
        if !deals_of(ctx, &recorder)?.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The cost of the goods handed over in the month to the shops that keep them at sale prices.
fn to_shop(ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<Amount> {
    let mut goods = Goods::of(ctx, org);
    let mut seen = HashSet::new();
    let mut sum = Amount::ZERO;
    for register in valued_registers(ctx.app()) {
        let q = MovementQuery::new(register.register, *org)
            .after(MomentBound::start_of_day(period.first_day()))
            .through(MomentBound::end_of_day(period.last_day()));
        for m in ctx.movements(&q)? {
            if m.sign < 0 && seen.insert(m.recorder_id) {
                sum += goods
                    .issued(&m.recorder_id)?
                    .iter()
                    .filter(|i| i.fate == Fate::ToShop)
                    .map(|i| i.cost)
                    .sum::<Amount>();
            }
        }
    }
    Ok(sum)
}
