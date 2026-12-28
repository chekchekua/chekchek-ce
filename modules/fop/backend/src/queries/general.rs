//! A FOP on the general system (ст. 177 ПКУ): the net income of a range, ПДФО 18 %
//! and the military levy 5 % from 1 January to the end of a quarter.

use crate::model::rates::{EsvExpenseBasis, FOP_GENERAL_ESV_EXPENSE_BASIS};
use crate::model::status::RateClass;
use module_sdk_ledger::acc;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::norms::keys as norms;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::RegisterRecord;
use serde::Serialize;

use crate::calculators::supplier_expense::former_rule_through;
use crate::domain::calendar::jan1;
use crate::domain::esv;
use crate::model::status::{System, Timeline};
use crate::queries::esv::{esv_month, esv_month_with};
use crate::queries::income;
use crate::registers::EXPENSE;
use crate::registers::fop_expense::{ExpenseRecord, OfClosedMonths};
use std::collections::VecDeque;

/// The net income of a FOP on the general system within a range (п. 177.2 ПКУ): income minus the
/// paid expenses. With `with_esv`, ЄСВ за себе is an expense too (пп. 177.4.3 ПКУ: «суми єдиного
/// внеску … у розмірах і порядку, встановлених законом»): the contribution **paid** within the
/// range ([`esv_expense`]). `with_esv = false` gives the net income before the contribution, from
/// which the ЄСВ chain takes the base of a month ([`esv_chain`]): the records that correct closed
/// months are not of that month ([`OfClosedMonths`]).
pub fn general_net(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    from: Date,
    to: Date,
    with_esv: bool,
) -> Result<Amount> {
    net_of_days(
        ctx,
        org,
        (from, to),
        with_esv,
        &ExpenseDays::of(ctx, org, to)?,
    )
}

/// The net income of the general system from 1 January to `to` with the expenses of the days `days`.
fn net_of_year(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    to: Date,
    days: &ExpenseDays,
) -> Result<Amount> {
    let from = jan1(Period::of(to).year_of());
    net_of_days(ctx, org, (from, to), true, days)
}

/// [`general_net`] with the expenses of the given days.
fn net_of_days(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    (from, to): (Date, Date),
    with_esv: bool,
    days: &ExpenseDays,
) -> Result<Amount> {
    let mut income = Amount::ZERO;
    for m in income::income_rows(ctx, org, from, to)? {
        let r = income::record(&m)?;
        if r.rate_class == Some(RateClass::General) {
            income += income::signed(&r);
        }
    }
    let mut expense = Amount::ZERO;
    for m in ctx.movements_of_period(EXPENSE, org, from, to, &DimFilter::new())? {
        let of_range = with_esv || m.attr::<OfClosedMonths>()?.is_none();
        if of_range && days.hold(m.moment.date) {
            expense += ExpenseRecord::from_movement(&m)?.amount;
        }
    }
    if with_esv {
        expense += esv_expense(ctx, org, from, to)?;
    }
    Ok(income - expense)
}

/// The days whose expenses reduce the income of the general system: all but those of the single tax.
/// The income of the days of the single tax is not in the net income, so what was paid for it is not
/// either (п. 177.2, пп. 2 п. 297.1 ПКУ). The records of the closing stand on the last day of the
/// month, after the termination too, and are of the general system. Formerly the expenses of the whole
/// year were counted, and a range that ends by the last day of the former rule
/// ([`SUPPLIER_PAYMENTS`](crate::model::changed_rules::SUPPLIER_PAYMENTS)) is counted so through its
/// last quarter that was taxed ([`taxed_through`]).
pub(crate) struct ExpenseDays {
    /// Every day through this one counts.
    former: Option<Date>,
    timeline: Timeline,
}

impl ExpenseDays {
    /// Of a range that ends on `to`.
    pub(crate) fn of(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: &Id,
        to: Date,
    ) -> Result<Self> {
        let timeline = Timeline::load(ctx, org)?;
        let former = match former_rule_through(ctx, org)? {
            Some(last) if to <= last => taxed_through(&timeline, to),
            _ => None,
        };
        Ok(ExpenseDays { former, timeline })
    }

    /// Of the tax from the start of the year to the end of a quarter: the former rule counted every
    /// day of it for the quarters it taxed, and they keep their tax ([`given_before`]).
    fn of_quarter(ctx: &dyn module_sdk_ledger::BoundedReads, org: &Id, end: Date) -> Result<Self> {
        let timeline = Timeline::load(ctx, org)?;
        let former = former_rule_through(ctx, org)?;
        let of_former = taxed_by_former(&timeline, former, Period::of(end));
        Ok(ExpenseDays {
            former: of_former.then_some(end),
            timeline,
        })
    }

    /// Every day through `to`, as the former rule.
    fn all(ctx: &dyn module_sdk_ledger::BoundedReads, org: &Id, to: Date) -> Result<Self> {
        Ok(ExpenseDays {
            former: Some(to),
            timeline: Timeline::load(ctx, org)?,
        })
    }

    pub(crate) fn hold(&self, date: Date) -> bool {
        self.former.is_some_and(|last| date <= last) || !self.timeline.taxed_single_on(date)
    }
}

/// Whether the former rule, in force through `former`, gave the quarter that ends with the month
/// `quarter` its tax. It gave none to a quarter whose last month was not on the general system any
/// more: the difference of such a quarter is counted by the rule of today.
fn taxed_by_former(timeline: &Timeline, former: Option<Date>, quarter: Period) -> bool {
    former.is_some_and(|last| quarter.last_day() <= last) && general_in(timeline, quarter)
}

/// The quarters of the year of `through` ended by that day for which the tax of the general system
/// is counted (their last month is on it), by their last months.
fn taxed_quarters(timeline: &Timeline, through: Date) -> Vec<Period> {
    let month = Period::of(through);
    month
        .year_start()
        .through(month)
        .filter(|p| p.is_quarter_end() && p.last_day() <= through && general_in(timeline, *p))
        .collect()
}

/// Whether a month of the quarter that ends with `quarter` is on the general system.
fn general_in_quarter(timeline: &Timeline, quarter: Period) -> bool {
    quarter
        .quarter_start()
        .through(quarter)
        .any(|month| general_in(timeline, month))
}

/// ПДФО and the military levy.
type Taxes = (Amount, Amount);

fn taxes(tax: GeneralTax) -> Taxes {
    (tax.pdfo, tax.military_levy)
}

/// The taxes from the start of the year to the end of `month` by the former rule.
fn by_former(ctx: &ReadCtx<'_>, org: &Id, month: Period) -> Result<Taxes> {
    let end = month.last_day();
    let net = net_of_year(ctx, org, end, &ExpenseDays::all(ctx, org, end)?)?;
    Ok(taxes(tax_of(ctx, net, end)?))
}

/// The taxes from the start of the year given before the quarter that ends with `quarter`.
///
/// Each closed quarter of the former rule was given the tax of the year less that of the quarter
/// before it, both with the expenses of the days of the single tax. So a quarter closed by then takes
/// off the same, and the first open one takes off the sum of what the closed quarters were given: a
/// quarter of the single tax between them was given nothing.
pub(crate) fn given_before(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    quarter: Period,
) -> Result<Taxes> {
    if quarter.month() <= 3 {
        return Ok((Amount::ZERO, Amount::ZERO));
    }
    let before = quarter.prev_quarter();
    let former = former_rule_through(ctx, org)?;
    if taxed_by_former(timeline, former, quarter) {
        return by_former(ctx, org, before);
    }

    let first = quarter.year_start();
    let earlier: Vec<Period> = first
        .through(before)
        .filter(|p| p.is_quarter_end())
        .collect();
    // A quarter counted by the rule of today before this one took the difference already.
    let counted = |q: &Period| {
        former.is_none_or(|last| q.last_day() > last) && general_in_quarter(timeline, *q)
    };
    if former.is_none_or(|last| last < first.first_day()) || earlier.iter().any(counted) {
        return Ok(taxes(general_tax(ctx, org, before.last_day())?));
    }
    given_to_closed(ctx, org, timeline, former, &earlier)
}

/// The taxes given to the closed quarters of a year.
fn given_to_closed(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    former: Option<Date>,
    quarters: &[Period],
) -> Result<Taxes> {
    let mut given = (Amount::ZERO, Amount::ZERO);
    for quarter in quarters {
        if taxed_by_former(timeline, former, *quarter) {
            let now = by_former(ctx, org, *quarter)?;
            let prev = match quarter.month() > 3 {
                true => by_former(ctx, org, quarter.prev_quarter())?,
                false => (Amount::ZERO, Amount::ZERO),
            };
            given.0 += now.0 - prev.0;
            given.1 += now.1 - prev.1;
        } else if general_in_quarter(timeline, *quarter) {
            // Closed without its tax: the correction of the earlier quarter enters the difference.
            given = taxes(general_tax(ctx, org, quarter.last_day())?);
        }
    }
    Ok(given)
}

/// What the closed quarters of the former rule left untaxed in the year of `last`, its last day: the
/// expenses `on_single` of the days of the single tax as far as they made the income of the closed
/// quarters smaller.
pub(crate) fn untaxed_by_single(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    last: Date,
    on_single: Amount,
) -> Result<Amount> {
    let income = |month: Period| {
        let end = month.last_day();
        net_of_year(ctx, org, end, &ExpenseDays::all(ctx, org, end)?)
    };
    let quarters = taxed_quarters(timeline, last);
    let Some(end) = quarters.last() else {
        return Ok(Amount::ZERO);
    };
    let right = (income(*end)? + on_single).max_of(Amount::ZERO);
    let mut taxed = Amount::ZERO;
    for quarter in &quarters {
        taxed += income(*quarter)?.max_of(Amount::ZERO);
        if quarter.month() > 3 {
            taxed -= income(quarter.prev_quarter())?.max_of(Amount::ZERO);
        }
    }
    Ok((right - taxed).min_of(on_single).max_of(Amount::ZERO))
}

/// The end of the last quarter of the year of `day` ended by then for which the tax of the general
/// system is counted.
pub(crate) fn taxed_through(timeline: &Timeline, day: Date) -> Option<Date> {
    taxed_quarters(timeline, day).last().map(|p| p.last_day())
}

/// Whether ЄСВ за себе of a FOP on the general system is an expense when paid on `date`: the norm
/// choice `fop.general_esv_expense_basis` (the version PAID from 01.01.2026). chekchek computed
/// earlier years with the contribution accrued for their months, and they were declared that way,
/// so they stay as they are.
pub(crate) fn paid_basis(ctx: &dyn module_sdk_ledger::BoundedReads, date: Date) -> Result<bool> {
    Ok(match FOP_GENERAL_ESV_EXPENSE_BASIS.on(ctx, date)? {
        EsvExpenseBasis::Paid => true,
        EsvExpenseBasis::Accrued => false,
    })
}

/// The ЄСВ за себе that is an expense of a FOP on the general system within `from..=to` (whole
/// months).
///
/// The record of the income and expense book is made on the day of the payment «на підставі
/// первинних документів … про … документально підтверджені витрати» (Порядок № 261, розд. I п. 1;
/// графа 5 lists the documents «що засвідчують факт оплати», графа 8 the «сума … єдиного внеску»),
/// which is the cash basis of п. 177.2 ПКУ. So the contribution is an expense when paid: the
/// expense of a month of [`esv_chain`], one rule for ПДФО and for the base of ЄСВ itself. A range
/// that starts while the basis is the accrual takes the contribution accrued for its months.
pub fn esv_expense(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Amount> {
    let timeline = Timeline::load(ctx, org)?;
    if !paid_basis(ctx, from)? {
        let mut expense = Amount::ZERO;
        let mut p = Period::of(from);
        while p.first_day() <= to {
            if let Some(m) = esv_month(ctx, org, &timeline, p)? {
                expense += m.esv;
            }
            p = p.next();
        }
        return Ok(expense);
    }
    let (a, b) = (Period::of(from), Period::of(to));
    Ok(esv_chain(ctx, org, &timeline, b)?
        .months
        .iter()
        .filter(|m| a <= m.period && m.period <= b)
        .fold(Amount::ZERO, |sum, m| sum + m.expense))
}

/// The ЄСВ за себе in the expenses of the months of the general system within `months`, the same
/// sums as [`esv_expense`].
pub fn esv_expense_months(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    timeline: &Timeline,
    (first, last): (Period, Period),
) -> Result<Vec<(Period, Amount)>> {
    let mut out = Vec::new();
    for m in esv_chain(ctx, org, timeline, last)?.months {
        if m.period < first || !general_in(timeline, m.period) {
            continue;
        }
        let expense = if paid_basis(ctx, m.period.first_day())? {
            m.expense
        } else {
            match m.esv {
                Some(esv) => esv.esv,
                None => continue,
            }
        };
        if expense.is_positive() {
            out.push((m.period, expense));
        }
    }
    Ok(out)
}

/// A month of [`EsvChain`].
#[derive(Debug, Clone)]
pub(crate) struct ChainMonth {
    pub period: Period,
    /// The contribution of the month (`None` if the person is not an entrepreneur in it).
    pub esv: Option<crate::queries::esv::EsvMonth>,
    /// ЄСВ за себе that is an expense of the month on the general system.
    pub expense: Amount,
}

/// The contributions of ЄСВ за себе of a FOP month by month from the first status record, with the
/// payments that cover them (TEMPORARY, the program's reading).
#[derive(Debug, Clone, Default)]
pub(crate) struct EsvChain {
    pub months: Vec<ChainMonth>,
}

impl EsvChain {
    /// The contribution of a month of the chain.
    pub(crate) fn month(&self, period: Period) -> Option<crate::queries::esv::EsvMonth> {
        self.months
            .iter()
            .find(|m| m.period == period)
            .and_then(|m| m.esv.clone())
    }
}

/// The chain of ЄСВ за себе through `through` (a provisional decision): every hryvnia paid is an
/// expense of one month, the same for ПДФО and for the base of ЄСВ.
///
/// The payments (Дт 651 «ЄСВ за себе» Кт 30, 31, 33) cover the obligations in the order of their
/// periods: first the debt of the opening balances, then the months. The part of a payment that
/// covers the debt of the opening balances or an earlier month is an expense of the month of the
/// payment; money left over (paid ahead) is an expense of the month whose contribution it covers.
/// Only expenses of the general system count: a month on the general system whose basis is the
/// payment ([`paid_basis`]), or the opening debt of a FOP on the general system. A month of an
/// earlier year (already an expense of that year under the former rule) and a month on the single
/// tax do not count.
///
/// For a month on the general system with the payment basis, the base of ЄСВ is the net income
/// before the contribution less the expense of the month ([`esv::own_month_esv`]): п. 2 ч. 1 ст. 7
/// Закону № 2464-VI says «сума доходу …, що підлягає обкладенню податком на доходи фізичних осіб»,
/// the net income of п. 177.2 ПКУ after пп. 177.4.3 ПКУ.
pub(crate) fn esv_chain(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    timeline: &Timeline,
    through: Period,
) -> Result<EsvChain> {
    let mut chain = EsvChain::default();
    let Some(first) = timeline.records.iter().map(|r| r.valid_from).min() else {
        return Ok(chain);
    };
    let (opening, payments) = esv_flows(ctx, org, timeline, through.last_day())?;
    // The obligations not yet covered, in the order of their periods: (left, an expense when paid).
    let mut queue: VecDeque<(Amount, bool)> = opening.into();
    // Money paid beyond the obligations so far: it covers the next contributions.
    let mut credit = Amount::ZERO;
    let mut payments = payments.into_iter().peekable();
    let mut p = Period::of(first);
    while p <= through {
        let (a, b) = (p.first_day(), p.last_day());
        // Paid in the month for the opening debt and the months before.
        let mut past = Amount::ZERO;
        while let Some((date, amount)) = payments.next_if(|(d, _)| *d <= b) {
            let counted = cover(&mut queue, &mut credit, amount);
            if date >= a {
                past += counted;
            }
        }
        let by_payment = paid_basis(ctx, a)?;
        let money = credit;
        let m = esv_month_with(ctx, org, timeline, p, &mut |net, rates| {
            Ok(if by_payment {
                esv::own_month_esv(net - past, money, rates)
            } else {
                // Years on the accrual basis stay as declared («Роки до 2026»).
                esv::general_esv(net, rates)
            })
        })?;
        let counts = general_in(timeline, p) && by_payment;
        let mut expense = past;
        if let Some(e) = m.as_ref().map(|m| m.esv).filter(|e| e.is_positive()) {
            let own = credit.min_of(e);
            credit -= own;
            if counts {
                expense += own;
            }
            if e > own {
                // The month of the registration of groups 1–2 is followed by the single tax, whose days
                // have no expenses: its contribution is one only when paid within the month.
                queue.push_back((e - own, counts && general_status_in(timeline, p)));
            }
        }
        chain.months.push(ChainMonth {
            period: p,
            esv: m,
            expense,
        });
        p = p.next();
    }
    Ok(chain)
}

/// Pays `amount` into the obligations in their order; the rest is `credit`. Returns the part
/// that covered obligations that are an expense.
fn cover(queue: &mut VecDeque<(Amount, bool)>, credit: &mut Amount, amount: Amount) -> Amount {
    let mut rest = amount;
    let mut counted = Amount::ZERO;
    while rest.is_positive() {
        let Some(front) = queue.front_mut() else {
            break;
        };
        let part = rest.min_of(front.0);
        if front.1 {
            counted += part;
        }
        rest -= part;
        front.0 -= part;
        if !front.0.is_positive() {
            queue.pop_front();
        }
    }
    *credit += rest;
    counted
}

/// The ЄСВ за себе debt of the opening balances (the amount, and whether it is an expense when
/// paid: the FOP is on the general system the day after) and the payments of the contribution up to
/// `to`, in date order.
type Flows = (Vec<(Amount, bool)>, Vec<(Date, Amount)>);

fn esv_flows(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    timeline: &Timeline,
    to: Date,
) -> Result<Flows> {
    let Some(tax) = crate::model::taxes::FopTax::EsvSelf.find(ctx)? else {
        return Ok((Vec::new(), Vec::new()));
    };
    let account = module_sdk_ledger::core_catalogs::tax_account(&tax)?;
    let id = tax.id.to_string();
    // The entries of the ЄСВ account filtered by the tax, its first subconto.
    let chart = ctx.chart()?;
    let entries = ctx.key_entries(org, &SubcontoKey::new(&account, &id), None, Some(to))?;
    let mut opening = Vec::new();
    for e in &entries {
        if chart.is_under(&e.entry.dr, module_sdk_ledger::acc::OPENING_BALANCES.code())
            && chart.is_under(&e.entry.cr, &account)
            && e.entry.cr_sub[0].as_deref() == Some(id.as_str())
            && e.entry.amount.is_positive()
        {
            let start = dates::next_day(e.moment.date);
            let general = timeline
                .on(start)
                .map(OnDate::into_value)
                .is_some_and(|s| s.system == System::General);
            opening.push((e.entry.amount, general));
        }
    }
    let mut payments: Vec<(Date, Amount)> = entries
        .iter()
        .filter(|e| {
            chart.is_under(&e.entry.dr, &account)
                && e.entry.dr_sub[0].as_deref() == Some(id.as_str())
                && [
                    acc::CASH.code(),
                    acc::BANK_ACCOUNTS.code(),
                    acc::OTHER_FUNDS.code(),
                ]
                .iter()
                .any(|m| e.entry.cr.starts_with(m))
        })
        .map(|e| (e.moment.date, e.entry.amount))
        .collect();
    payments.sort_by_key(|(d, _)| *d);
    Ok((opening, payments))
}

/// ПДФО 18 % і ВЗ 5 % FOP on the general system, cumulative from 1 January to the end of a
/// quarter (п. 177.5.1 ПКУ; п. 16¹ підрозд. 10 розд. XX ПКУ).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneralTax {
    pub net_income: Amount,
    pub pdfo: Amount,
    pub military_levy: Amount,
}

pub fn general_tax(ctx: &ReadCtx<'_>, org: &Id, end: Date) -> Result<GeneralTax> {
    // ЄСВ за себе is an expense of a ФОП on the general system (пп. 177.4.3 ПКУ).
    let net = net_of_year(ctx, org, end, &ExpenseDays::of_quarter(ctx, org, end)?)?;
    tax_of(ctx, net, end)
}

/// The tax of a net income by the rates of the day `end`.
pub fn tax_of(ctx: &ReadCtx<'_>, net: Amount, end: Date) -> Result<GeneralTax> {
    let base = net.max_of(Amount::ZERO);
    // Under п. 167.1 ПКУ the rate is 18 % from 01.01.2016; before that there were two rates, which
    // are not computed.
    let pdfo_rate = norms::PDFO_RATE
        .on(ctx, end)?
        .ok_or_else(|| Error::business(norms::PDFO_RATE_BEFORE_2016))?;
    // The military levy exists from 03.08.2014 (Закон № 1621-VII): before, no levy (B).
    let military_levy = match norms::MILITARY_LEVY_RATE.on(ctx, end)? {
        Some(rate) => base.percent(rate, Rounding::Kopeck),
        None => Amount::ZERO,
    };
    Ok(GeneralTax {
        net_income: net,
        // ПДФО 18 % і ВЗ 5 % чистого доходу (п. 177.2 ПКУ, пп. 1.2 п. 16¹ підрозд. 10 розд. XX
        // ПКУ), to the kopeck
        pdfo: base.percent(pdfo_rate, Rounding::Kopeck),
        military_levy,
    })
}

/// Whether the months `first..=last` have a tax of the general system to count, although the status
/// ended before the last of them. The month of the registration of groups 1–2 has one only with
/// income: without it there is nothing to pay or to declare.
pub fn taxed_in(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    timeline: &Timeline,
    (first, last): (Period, Period),
) -> Result<bool> {
    for month in first.through(last) {
        if general_status_in(timeline, month)
            || general_in(timeline, month) && has_general_income(ctx, org, month)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn has_general_income(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    month: Period,
) -> Result<bool> {
    for m in income::income_rows(ctx, org, month.first_day(), month.last_day())? {
        if income::record(&m)?.rate_class == Some(RateClass::General) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a FOP has a day of the general system in a month, the month of the registration of groups
/// 1–2 included.
pub fn general_in(timeline: &Timeline, period: Period) -> bool {
    timeline
        .periods(period.first_day(), period.last_day())
        .iter()
        .any(|(_, last, _)| timeline.general_on(*last))
}

/// Whether the tax status of a FOP is the general system in a month.
pub fn general_status_in(timeline: &Timeline, period: Period) -> bool {
    timeline
        .periods(period.first_day(), period.last_day())
        .iter()
        .any(|(_, _, s)| s.system == System::General)
}
