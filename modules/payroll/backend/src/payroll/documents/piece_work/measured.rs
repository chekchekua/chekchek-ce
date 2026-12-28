//! The piece-rate pay by the measures that the documents of other modules keep: the kilometres and
//! the trips of the waybills of a driver, the revenue of a shop
//! ([`module_sdk_ledger::ports::MeasuredWorks`]), at the rates of the employee's card
//! ([`crate::payroll::extensions::output_rates`]).
//!
//! * КЗпП ст. 97 ч. 1–2: the enterprise sets the piece rates. Інструкція № 5 п. 2.1.2: a percent of
//!   the revenue is the basic wage when it is the whole pay; п. 2.2.3: next to a salary it is the
//!   additional one (the kind «Відсоток від виручки»).
//! * A document is one row of the payroll of its month with the document as the source, as a row of
//!   an order: the first half of the month, a dismissal and the next payroll take it by the same
//!   rules ([`super::rows_t`]).
//! * The pay of a month is rounded once: a document gets the pay of all the work up to it less the
//!   pay of the work before it, so the rows add up to `round2(quantity of the month × rate)`.
//! * Whose the revenue of a day is, the card states ([`super::shop_days`]).

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kernel::trace::{Calc, DocRef, Source, Trace, Unit, Val};
use module_sdk_ledger::kinds::Employee as EmployeeKind;
use module_sdk_ledger::ports::{MeasuredWork, MeasuredWorks, WorkMeasure, WorkOf};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::Ref;
use rust_decimal_macros::dec;

use super::shop_days::{Share, ShopDays};
use crate::hr::{Employee, Timeline};
use crate::payroll::calc::salary::{RowTraces, calc_of, sum_of};
use crate::payroll::calc::{AccrualRow, Env};
use crate::payroll::explain::salary as rule;
use crate::payroll::extensions::output_rates::{OutputRate, Pay, in_force};
use crate::payroll::model::catalogs::accrual_kind::kind_codes;

/// The pay by one document.
pub(super) struct PaidWork {
    pub document: DocRef,
    pub amount: Amount,
    /// Whether the pay is a percent of the revenue.
    is_commission: bool,
    /// The quantities with their rates.
    text: String,
    trace: Option<Trace>,
}

/// What the documents of the month `p` dated up to `to` measure, by date; the measures of a document
/// stand together. From the first day, because the pay is rounded over the month.
pub(super) fn works_of_month(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    p: Period,
    to: NaiveDate,
) -> Result<Vec<MeasuredWork>> {
    let mut out = Vec::new();
    for module in ctx.app().contributions::<dyn MeasuredWorks>() {
        out.extend(
            module
                .item()
                .works(ctx, Ref::new(*org), p.first_day(), to)?,
        );
    }
    out.sort_by_key(|w| w.document.date);
    Ok(out)
}

/// Whether a document of the month `p` measures a work paid by the measure.
pub(crate) fn has_works(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    p: Period,
) -> Result<bool> {
    Ok(!works_of_month(ctx, org, p, p.last_day())?.is_empty())
}

/// The pay by the `works` of a month at the `rates` of an employee, of the part of each that is
/// `his`.
pub(super) fn paid(
    works: &[MeasuredWork],
    rates: &[OutputRate],
    on: bool,
    his: impl Fn(&MeasuredWork, Pay) -> Result<Option<Share>>,
) -> Result<Vec<PaidWork>> {
    // His quantity of the month before the document, by the row of the card.
    let mut before: BTreeMap<usize, Exact> = BTreeMap::new();
    let mut out = Vec::new();
    for of_document in works.chunk_by(|a, b| a.document.id == b.document.id) {
        let mut c = calc_of(on);
        let (mut parts, mut texts, mut is_commission) = (Vec::new(), Vec::new(), false);
        for work in of_document {
            let shop = match work.of {
                WorkOf::Shop(warehouse) => Some(warehouse),
                WorkOf::Employee(_) => None,
            };
            let Some((row, rate)) = in_force(rates, work.measure, shop, work.document.date) else {
                continue;
            };
            let Some(share) = his(work, rate.pay)? else {
                continue;
            };
            let quantity = quantity_t(&mut c, work);
            let quantity = share.of_t(&mut c, quantity)?;
            let earlier = before.entry(row).or_default();
            parts.push(part_t(&mut c, &quantity, work.measure, rate.pay, *earlier));
            let quantity = Exact::new(quantity.decimal());
            *earlier += quantity;
            texts.push(text_of(work, quantity, rate.pay));
            is_commission |= work.measure.is_revenue();
        }

        let Some(first) = of_document.first().filter(|_| !parts.is_empty()) else {
            continue;
        };
        let sum = sum_of(&mut c, &parts);
        if sum.is_zero() {
            continue;
        }
        out.push(PaidWork {
            document: first.document.clone(),
            amount: sum.amount(),
            is_commission,
            text: texts.join("; "),
            trace: c.finish(rule::MEASURED_WORK, &sum),
        });
    }
    Ok(out)
}

/// What the document measures, whoever's it is.
fn quantity_t(c: &mut Calc, work: &MeasuredWork) -> Val {
    let (code, unit) = if work.measure.is_revenue() {
        ("revenue", Unit::Money)
    } else {
        ("quantity", Unit::Qty)
    };
    c.operand(code, work.quantity.decimal(), unit, || {
        Source::document(work.document.clone())
    })
}

/// The pay by a measure of a document: `round2((before + quantity) × rate) − round2(before × rate)`,
/// where `before` is the quantity of the earlier documents of the month at the same rate.
fn part_t(c: &mut Calc, quantity: &Val, measure: WorkMeasure, pay: Pay, before: Exact) -> Val {
    let rate = match pay {
        Pay::PerUnit(rate) => {
            c.operand("pieceRate", rate.decimal(), Unit::MoneyExact, Source::Input)
        }
        Pay::OfRevenue(commission) => c.rate(
            "revenueShare",
            commission.percent.value() / dec!(100),
            Source::Input,
        ),
    };
    if before.is_zero() {
        let earned = c.mul(quantity, &rate);
        return c.money(&earned);
    }

    let (code, unit) = if measure.is_revenue() {
        ("revenueBefore", Unit::Money)
    } else {
        ("quantityBefore", Unit::Qty)
    };
    let before = c.operand(code, before.decimal(), unit, Source::Input);
    let all = c.add(&before, quantity);
    let all = c.mul(&all, &rate);
    let all = c.money(&all);
    let earlier = c.mul(&before, &rate);
    let earlier = c.money(&earlier);
    c.sub(&all, &earlier)
}

/// «пробіг 120 км × 1,50», «3 % виручки з ПДВ 6 000,00», «3 % виручки з ПДВ 60 000,00 (частка дня,
/// у магазині 120 000,00)»; `his` is the employee's part.
fn text_of(work: &MeasuredWork, his: Exact, pay: Pay) -> String {
    let quantity = his.decimal();
    match (work.measure, pay) {
        (WorkMeasure::Revenue | WorkMeasure::RevenueNet, Pay::OfRevenue(commission)) => {
            let taxes = if work.measure == WorkMeasure::Revenue {
                "з ПДВ"
            } else {
                "без ПДВ й акцизу"
            };
            let shared = if his == work.quantity {
                String::new()
            } else {
                format!(
                    " (частка дня, у магазині {})",
                    format::decimal(work.quantity.decimal(), 2, 2)
                )
            };
            format!(
                "{} % виручки {taxes} {}{shared}",
                format::decimal(commission.percent.value(), 0, 4),
                format::decimal(quantity, 2, 2)
            )
        }
        (WorkMeasure::Trips, Pay::PerUnit(rate)) => format!(
            "рейси {} × {}",
            format::decimal(quantity, 0, 0),
            format::decimal(rate.decimal(), 2, 4)
        ),
        (WorkMeasure::Mileage, Pay::PerUnit(rate)) => format!(
            "пробіг {} км × {}",
            format::decimal(quantity, 0, 3),
            format::decimal(rate.decimal(), 2, 4)
        ),
        // `of_card` gives a measure the rate of its own unit only.
        (WorkMeasure::Revenue | WorkMeasure::RevenueNet, Pay::PerUnit(_))
        | (WorkMeasure::Trips | WorkMeasure::Mileage, Pay::OfRevenue(_)) => String::new(),
    }
}

/// Whether the work is that of the driver `employee`.
pub(super) fn is_of(work: &MeasuredWork, employee: Ref<EmployeeKind>) -> bool {
    work.of == WorkOf::Employee(employee)
}

/// The accrual rows by the documents of the month `p` dated up to `to`, for the employees with rates
/// in their cards, with the trace of the amount when `on`.
pub(super) fn rows_t(
    env: &Env<'_>,
    (p, to): (Period, NaiveDate),
    on: bool,
) -> Result<Vec<(AccrualRow, RowTraces)>> {
    let rated = rated(env)?;
    if rated.is_empty() {
        return Ok(Vec::new());
    }
    let works = works_of_month(env.ctx, &env.org, p, to)?;
    if works.is_empty() {
        return Ok(Vec::new());
    }
    let days = ShopDays::read(env, &rated, &works)?;

    let mut out = Vec::new();
    for r in rated {
        let his = |work: &MeasuredWork, pay: Pay| {
            if !r.timeline.is_employed_on(work.document.date) {
                return Ok(None);
            }
            Ok(match pay {
                Pay::PerUnit(_) => is_of(work, r.employee.reference()).then_some(Share::Whole),
                Pay::OfRevenue(commission) => days.share(work, &r.employee.id, commission),
            })
        };
        for paid in paid(&works, r.rates, on, his)? {
            out.push(row(env, (r.employee, &r.timeline), p, paid)?);
        }
    }
    Ok(out)
}

/// An employee paid by the measures: the rates of the card.
pub(super) struct Rated<'e> {
    pub employee: &'e Employee,
    pub timeline: Timeline,
    pub rates: &'e [OutputRate],
}

/// The employees of the organization with rates in their cards.
pub(super) fn rated<'e>(env: &'e Env<'_>) -> Result<Vec<Rated<'e>>> {
    let mut out = Vec::new();
    for employee in env.employees().filter(|e| !e.employment.is_contractor()) {
        let rates = env.output_rates(&employee.id);
        if !rates.is_empty() {
            out.push(Rated {
                employee,
                timeline: Timeline::load(env.ctx, &env.org, employee)?,
                rates,
            });
        }
    }
    Ok(out)
}

/// The accrual row of the pay by one document.
fn row(
    env: &Env<'_>,
    (emp, tl): (&Employee, &Timeline),
    p: Period,
    paid: PaidWork,
) -> Result<(AccrualRow, RowTraces)> {
    let day = paid.document.date;
    let has_salary = tl
        .terms_on(day)
        .is_some_and(|t| t.value().salary.is_positive());
    let kind = if paid.is_commission && has_salary {
        kind_codes::SALES_COMMISSION
    } else {
        kind_codes::PIECE_WORK
    };

    let mut row = AccrualRow::new(
        emp.reference(),
        env.kinds.by_code(kind)?.reference(),
        p,
        paid.amount,
    );
    // The place of the expense is that of the day of the document.
    (row.from, row.to) = (Some(day), Some(day));
    row.source = Some(paid.document.id);
    let title = env.ctx.document_title(&paid.document.id)?;
    row.note = match title {
        Some(title) => format!("Оплата за показниками: {} ({title})", paid.text),
        None => format!("Оплата за показниками: {}", paid.text),
    };
    let traces = paid.trace.into_iter().map(|t| ("amount", t)).collect();
    Ok((row, traces))
}

#[cfg(test)]
mod tests {
    use super::*;
    use module_sdk_ledger::kernel::{Percent, Price};
    use module_sdk_ledger::kinds::Warehouse;

    use crate::payroll::extensions::output_rates::{Commission, RevenueDays, RevenueSplit};

    fn work(day: u32, measure: WorkMeasure, quantity: Exact) -> MeasuredWork {
        let date = NaiveDate::from_ymd_opt(2026, 11, day).unwrap();
        MeasuredWork {
            document: DocRef::new(Id::new(), "sample", day.to_string(), date),
            of: WorkOf::Shop(Ref::<Warehouse>::new(Id::new())),
            measure,
            quantity,
            is_assumed: false,
        }
    }

    #[test]
    fn the_rows_add_up_to_the_pay_of_the_month_rounded_once() {
        let start = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        let rates = [OutputRate {
            from: start,
            measure: WorkMeasure::Revenue,
            warehouse: None,
            pay: Pay::OfRevenue(Commission {
                percent: Percent::new(dec!(3)),
                days: RevenueDays::WorkedDays,
                split: RevenueSplit::Each,
            }),
        }];
        // 100,17 × 3 % = 3,0051 a day: rounded by the day, three days are 9,00; the month is
        // 300,51 × 3 % = 9,0153 → 9,02.
        let works: Vec<MeasuredWork> = (1..=3)
            .map(|day| work(day, WorkMeasure::Revenue, Exact::new(dec!(100.17))))
            .collect();

        let paid = paid(&works, &rates, false, |_, _| Ok(Some(Share::Whole))).unwrap();
        let sums: Vec<Amount> = paid.iter().map(|w| w.amount).collect();
        assert_eq!(
            sums.iter().copied().sum::<Amount>(),
            Amount::new(dec!(9.02))
        );
    }

    #[test]
    fn the_first_half_is_the_beginning_of_the_month() {
        let start = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
        let rates = [OutputRate {
            from: start,
            measure: WorkMeasure::Mileage,
            warehouse: None,
            pay: Pay::PerUnit(Price::new(dec!(1.255))),
        }];
        let works = [
            work(5, WorkMeasure::Mileage, Exact::new(dec!(121))),
            work(20, WorkMeasure::Mileage, Exact::new(dec!(133))),
        ];

        let half = paid(&works[..1], &rates, false, |_, _| Ok(Some(Share::Whole))).unwrap();
        let month = paid(&works, &rates, false, |_, _| Ok(Some(Share::Whole))).unwrap();
        assert_eq!(half[0].amount, month[0].amount);
    }
}
