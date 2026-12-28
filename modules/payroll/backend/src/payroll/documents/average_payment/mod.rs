//! Pay at average earnings in other cases: document `payroll.average_payment` («Оплата за середнім
//! заробітком»).
//!
//! The law preserves average earnings for a business trip (ст. 121 КЗпП), state and public duties
//! (ст. 119), a medical examination (ст. 169), donor days (ст. 124) and other cases. The average
//! follows Порядок № 100 (п. 2, п. 8): the earnings of the 2 calendar months before the month of
//! the event divided by the working days worked in those months
//! ([`crate::payroll::calc::average::AverageInputs::order_100_other`]). Pay = daily average ×
//! working days of the period (п. 8 абз. 1: «які мають бути оплачені»), that is, the days (shifts)
//! of the employee's schedule (the production calendar for the five-day 40-hour week); the daily
//! average is over the days worked by the same schedule ([`pay_days`]). The monthly payroll accrues
//! the days of each month (Dt 9x Ct 661, all taxes and ESV), and these days are not paid by the
//! salary. A business trip is paid by the salary of its days if that is higher (КЗпП ч. 5 ст. 121),
//! then with the kind `business_trip_contract`: pay for the work done, worked time for the
//! indexation.

pub mod print {
    pub mod average_payment_order;
}

use chrono::NaiveDate;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::explain::Subject;
use module_sdk_ledger::kernel::trace::{Calc, Reason, Source, Trace, Unit, Val};
use module_sdk_ledger::kernel::{Exact, Percent};
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::prelude::*;
use rust_decimal_macros::dec;

use crate::domain::average_stamp::{self, CalcWarnings};
use crate::domain::text::{fmt_amount, fmt_date};
use crate::hr::Employee;
use crate::hr::HR_REGISTER;
use crate::hr::{Absence, AbsenceKind, Timeline, doc_types};
use crate::hr::{Calendar, split_by_month};
use crate::hr::{average_gap_warning, check_absence, load_employee_opt, preview_inputs};
use crate::payroll::calc::average::{AverageInputs, AverageResult, PaidAverage};
use crate::payroll::calc::salary::contract_pay;
use crate::payroll::calc::{AccrualRow, Env};
use crate::payroll::documents::piece_work::trip::TripOrders;
use crate::payroll::domain::rules;
use crate::payroll::domain::rules::average::avg_reasons as r;
use crate::payroll::explain::average as rule;
use crate::payroll::model::catalogs::accrual_kind::{AccrualKind, kind_codes};
use crate::payroll::registers::payroll_accruals::{ACCRUALS, history_bound};
use crate::payroll::rules::notices::PayrollDocNotice;
use module_sdk_ledger::kernel::WorkingDays;
use module_sdk_ledger::kinds;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::typed::{
    AnyDocRef, DocDraft, DocFields, DocInvariants, DocTotals, FieldEnum, Ref, TypedRow,
};

module_sdk_ledger::document_kind!(
    /// «Оплата за середнім заробітком».
    pub AveragePayment = crate::hr::doc_types::AVERAGE_PAYMENT
);

module_sdk_ledger::typed_document!(AveragePayment => header = AveragePaymentHeader, totals = AveragePaymentTotals);

/// The reason the average earnings are kept.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AverageReason {
    #[value(code = "BUSINESS_TRIP", label = "Службове відрядження (ст. 121 КЗпП)")]
    BusinessTrip,
    #[value(
        code = "STATE_DUTY",
        label = "Виконання державних або громадських обов'язків (ст. 119 КЗпП)"
    )]
    StateDuty,
    #[value(code = "MEDICAL", label = "Обов'язковий медичний огляд (ст. 169 КЗпП)")]
    Medical,
    #[value(
        code = "DONOR",
        label = "День донації крові та відпочинку донора (ст. 124 КЗпП)"
    )]
    Donor,
    #[value(
        code = "TRAINING",
        label = "Підвищення кваліфікації з відривом від виробництва (ст. 122 КЗпП)"
    )]
    Training,
    #[value(
        code = "OTHER",
        label = "Інший випадок збереження середнього заробітку"
    )]
    Other,
}

impl AverageReason {
    /// The accrual kind of the pay: a business trip has its own (the 2-month average of ч. 5
    /// ст. 121 КЗпП), and every other reason uses «інші випадки».
    fn kind_code(self) -> &'static str {
        match self {
            AverageReason::BusinessTrip => kind_codes::BUSINESS_TRIP_AVG,
            AverageReason::StateDuty
            | AverageReason::Medical
            | AverageReason::Donor
            | AverageReason::Training
            | AverageReason::Other => kind_codes::AVERAGE_OTHER,
        }
    }
}

/// Reasons the average earnings are kept: `(code, label)`.
pub const AVERAGE_REASONS: &[(&str, &str)] = AverageReason::OPTIONS;

/// The header of «Оплата за середнім заробітком».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct AveragePaymentHeader {
    #[field(party(role = EMPLOYEE),
        label = "Працівник",
        choice(crate::hr::works_on(
            Self::F.start_date.name(),
            "на дату початку"
        ))
    )]
    pub employee: Ref<kinds::Employee>,
    #[field(
        label = "Підстава збереження середнього заробітку",
        default_value(json!(AverageReason::BusinessTrip.code()))
    )]
    pub reason: AverageReason,
    #[field(label = "Дата початку", derived(crate::documents::follow::DOCUMENT_DATE_RULE, &["date"]))]
    pub start_date: NaiveDate,
    #[field(label = "Дата закінчення", key)]
    pub end_date: NaiveDate,
    #[field(label = "Підстава (наказ, повістка, довідка)")]
    pub basis: Option<String>,
    #[field(
        label = "Робочих днів",
        read_only,
        computed,
        hint = "Рахується з дат початку й закінчення: робочі дні (зміни) за графіком роботи працівника, для п'ятиденки — за виробничим календарем"
    )]
    pub working_days: Option<WorkingDays>,
    #[field(
        label = "Середньоденна заробітна плата",
        read_only,
        hint = "Рахується із заробітку за розрахунковий період (Порядок № 100)"
    )]
    pub avg_daily: Option<Amount>,
    #[field(
        label = "Сума",
        read_only,
        hint = "Рахується: середньоденна заробітна плата × робочі дні"
    )]
    pub amount: Option<Amount>,
    #[field(
        label = "Розрахунок",
        ctor = text,
        read_only,
        computed,
        hint = "Заповнюється під час розрахунку документа: формули, середній заробіток і розрахунковий період"
    )]
    pub calculation: Option<String>,
    /// Stamp of the fill calculation: fingerprints of the base it read, and its warnings
    /// ([`crate::domain::average_stamp`]). Not a field of the form.
    #[field(no_meta)]
    pub average_stamp: Option<String>,
}

/// The totals: the pay.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct AveragePaymentTotals {
    #[field(no_meta, default)]
    pub total: Amount,
}

/// Working days of the period by month: `(month, from, to, days)`.
pub fn month_days(
    cal: &Calendar,
    start: NaiveDate,
    end: NaiveDate,
) -> Vec<(Period, NaiveDate, NaiveDate, u32)> {
    split_by_month(start, end)
        .into_iter()
        .map(|(p, f, t)| (p, f, t, cal.working_days(f, t)))
        .collect()
}

/// The days of `from..=to` paid by the average earnings by the employee's schedule
/// ([`crate::hr::Schedules::pay_days`]: Порядок № 100, п. 8 абз. 1; a business
/// trip too).
pub fn pay_days(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<u32> {
    Ok(env
        .schedules(&emp.id)?
        .pay_days(&env.cal, emp, tl, from, to))
}

/// [`month_days`] by the days of the employee's schedule ([`pay_days`]).
fn month_pay_days(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    start: NaiveDate,
    end: NaiveDate,
) -> Result<Vec<(Period, NaiveDate, NaiveDate, u32)>> {
    split_by_month(start, end)
        .into_iter()
        .map(|(p, f, t)| Ok((p, f, t, pay_days(env, emp, tl, f, t)?)))
        .collect()
}

/// Rows of the monthly payroll: the working days of month `p` covered by the documents.
pub fn payroll_rows(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    p: Period,
    facts: &crate::payroll::calc::History,
) -> Result<Vec<AccrualRow>> {
    Ok(payroll_rows_t(env, emp, tl, p, facts, false)?
        .into_iter()
        .map(|(row, _)| row)
        .collect())
}

/// [`payroll_rows`] with the trace of every row's amount (rule `payroll.average_pay`, with the
/// 2-month average nested). For a business trip the trace has both compared sums (by the terms of
/// the contract and by the average) and the reason for the choice (ч. 5 ст. 121 КЗпП). The trace is
/// always built, because the row note is written from it. The explanation of the fill
/// (`DocumentType::explain_filled`, origin `FILL`) keeps it when `on`, with the traces of the
/// working days, of the percent (100) and of the daily average in `base`. The exception is a higher
/// contract pay: then `base` is that pay per day, an operand of the amount.
pub fn payroll_rows_t(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    p: Period,
    facts: &crate::payroll::calc::History,
    on: bool,
) -> Result<Vec<(AccrualRow, crate::payroll::calc::salary::RowTraces)>> {
    if env
        .ctx
        .app()
        .document_meta(doc_types::AVERAGE_PAYMENT)
        .is_none()
    {
        return Ok(Vec::new());
    }
    // Uses the days of the employee's schedule (Порядок № 100, п. 8 абз. 1) for every reason, a
    // business trip too (the business trip order counts the same days, `hr.business_trip`).
    let sch = env.schedules(&emp.id)?;
    let schedule_day = |d: NaiveDate| sch.day(&env.cal, emp, tl, d).is_working();
    let absences = env.absences(&emp.id)?;
    let paid: Vec<_> = absences
        .of(&emp.id)
        .filter(|a| !absences.worked_trips.iter().any(|t| t.doc == a.doc))
        .chain(&absences.worked_trips)
        .filter(|a| {
            matches!(
                a.kind,
                AbsenceKind::AveragePaid | AbsenceKind::MilitaryAverage
            ) && a.from <= p.last_day()
                && p.first_day() <= a.to
        })
        .collect();
    // If no absence in the month is paid by the average, there is no average, and the initial data
    // are not read.
    if paid.is_empty() {
        return Ok(Vec::new());
    }
    let facts = facts.averaged(env)?;
    let norm_hours = env.norm_hours(emp, tl);
    let inputs = AverageInputs {
        cal: &env.cal,
        kinds: &env.kinds,
        employee: emp,
        timeline: tl,
        absences: &absences,
        facts,
        annual_bonus: env.policy(p)?.annual_bonus_avg_method,
        history_from: env.history_from,
        schedule_day: Some(&schedule_day),
        payroll_months: None,
        norm_hours: &norm_hours,
    };
    let orders = TripOrders::load(env.ctx, &env.org, &[emp.id], paid.iter().copied())?;
    let mut out = Vec::new();
    for a in paid {
        let doc = env.ctx.document(&a.doc)?;
        let reason = reason_of(&doc)?;
        // A call-up for military service before 19.07.2022 (ч. 3 ст. 119 КЗпП, the norm
        // `hr.military_service_keeps_average`) has its own kind with the flags of `average_other`.
        let kind_code = if a.kind == AbsenceKind::MilitaryAverage {
            kind_codes::MILITARY_AVERAGE
        } else {
            reason.kind_code()
        };
        let kind = env.kinds.by_code(kind_code)?;
        // The document has already warned about the gaps in its base period
        // (`average_gap_warning`).
        let avg = inputs.order_100_other(env.ctx, a.from)?.0.preliminary();
        let months = month_pay_days(env, emp, tl, a.from, a.to)?;
        for (action, from, to, days) in months {
            if action != p || days == 0 {
                continue;
            }
            out.extend(part_row_t(
                (env, emp, tl),
                (p, from, to, days),
                (a, orders.of(emp.reference(), AnyDocRef(a.doc), p)),
                &avg,
                kind,
                reason,
                on,
            )?);
        }
    }
    Ok(out)
}

/// The row of the days of a document that fall on the month, with its traces; `None` when the
/// piece-rate orders of the trip (`orders`) have paid its days in full.
fn part_row_t(
    (env, emp, tl): (&Env<'_>, &Employee, &Timeline),
    part: (Period, NaiveDate, NaiveDate, u32),
    (a, orders): (&Absence, Option<Amount>),
    avg: &PaidAverage,
    kind: &AccrualKind,
    reason: AverageReason,
    on: bool,
) -> Result<Option<(AccrualRow, crate::payroll::calc::salary::RowTraces)>> {
    let (p, from, to, days) = part;
    let mut c = Calc::on();
    let n = c.days("days", i64::from(days), || Source::calendar(from, to));
    let hundred = c.operand("percent", dec!(100), Unit::Percent, Source::Constant);
    let by_average = avg.pay_t(&mut c, &n, &hundred);

    let mut daily = avg.daily;
    let mut daily_trace = if on { avg.shown_trace() } else { None };
    let mut kind = kind;
    let v = if reason == AverageReason::BusinessTrip {
        let pay = trip_pay_t(
            &mut c,
            (env, emp, tl),
            part,
            (avg, orders),
            by_average,
            (&n, &hundred),
        )?;
        if pay.by_contract {
            // Paid by the contract: this is pay for work done, so it has its own kind
            // (worked time in the share of the indexation).
            kind = env.kinds.by_code(kind_codes::BUSINESS_TRIP_CONTRACT)?;
        }
        if let Some(per_day) = pay.per_day {
            (daily, daily_trace) = per_day;
        }
        pay.amount
    } else {
        by_average
    };

    if v.is_zero() && orders.is_some() {
        return Ok(None);
    }
    let trace = c.finish(rule::AVERAGE_PAY, &v);
    let explain = note_of(trace.as_ref(), avg);

    let mut row = AccrualRow::new(emp.reference(), kind.reference(), p, v.amount());
    row.from = Some(from);
    row.to = Some(to);
    row.days = i64::from(days);
    row.base = Some(daily);
    row.percent = Some(Percent::new(dec!(100)));
    row.source = Some(a.doc);
    row.note = format!(
        "{} {} ({}–{}), {days} роб. дн.: {explain}",
        kind.name,
        a.number,
        fmt_date(from),
        fmt_date(to),
    );

    let traces = if on {
        traces_of(trace, daily_trace, (from, to, days))
    } else {
        Vec::new()
    };
    Ok(Some((row, traces)))
}

/// The reason of the payment by the average.
fn reason_of(doc: &Document) -> Result<AverageReason> {
    // The business-trip order pays as the reason «відрядження».
    Ok(if doc.doc_type == crate::hr::BUSINESS_TRIP {
        AverageReason::BusinessTrip
    } else {
        // A blank or unknown reason counts as «інший випадок».
        doc.header
            .read(AveragePaymentHeader::F.reason)?
            // saturate: a blank reason is «інший випадок», the default of the declaration
            .unwrap_or(AverageReason::Other)
    })
}

/// The pay for the days of a business trip, and the pay per day if it is that of the contract.
///
/// КЗпП ч. 5 ст. 121: work on a business trip is paid «відповідно до умов, визначених
/// трудовим або колективним договором, і розмір такої оплати праці не може бути нижчим
/// середнього заробітку», that is, by the salary of these days if it is higher than the
/// average, otherwise by the average. The average side is compared unrounded (the
/// unrounded daily average × the days): a salary above it is never below the rounded
/// average, and a salary not above it is never above that average.
fn trip_pay_t(
    c: &mut Calc,
    (env, emp, tl): (&Env<'_>, &Employee, &Timeline),
    part: (Period, NaiveDate, NaiveDate, u32),
    (avg, orders): (&PaidAverage, Option<Amount>),
    by_average: Val,
    (n, hundred): (&Val, &Val),
) -> Result<TripPay> {
    let (p, from, to, days) = part;
    let contract = contract_pay(env, emp, tl, p, from, to)?;
    let by_avg = by_average.amount();
    let by_avg_exact = avg.day_rate() * Exact::new(days.into());

    // The terms of the contract: the salary of the days and the orders of the trip.
    let by_terms = match orders {
        Some(orders) => contract + orders,
        None => contract,
    };
    if by_terms.exact() > by_avg_exact {
        return trip_by_contract_t(c, emp, part, (contract, orders, by_avg), (n, hundred));
    }

    if let Some(orders) = orders {
        return Ok(trip_above_orders_t(c, emp, part, avg, (orders, by_average)));
    }

    c.note(|| beside_contract(Reason::new(r::TRIP_AVERAGE_NOT_LOWER), contract, by_avg));
    Ok(TripPay {
        amount: by_average,
        per_day: None,
        by_contract: false,
    })
}

/// The reason with the salary of the days of the trip and their pay by the average.
fn beside_contract(reason: Reason, contract: Amount, by_avg: Amount) -> Reason {
    reason
        .param("contract", contract)
        .param("byAverage", by_avg)
}

/// The reason `code` with the pay by the orders of the trip.
fn with_orders(code: &'static str, orders: Amount) -> Reason {
    Reason::new(code).param("orders", orders)
}

/// The salary of the days of a trip: with its orders it is above the average.
fn trip_by_contract_t(
    c: &mut Calc,
    emp: &Employee,
    (_, from, to, days): (Period, NaiveDate, NaiveDate, u32),
    (contract, orders, by_avg): (Amount, Option<Amount>, Amount),
    (n, hundred): (&Val, &Val),
) -> Result<TripPay> {
    let id = emp.id;
    let cv = c.amount("contract", contract, || {
        Source::register(HR_REGISTER)
            .filter("employee", id)
            .filter("from", from)
            .filter("to", to)
    });

    // The salary of the days is not rounded per day, only the result (salary × days / norm, once),
    // so the salary taken off for the days of the trip and the pay for them agree. The days of a
    // month part are not zero (the caller skips zero ones).
    let per_day = c.div(&cv, n).ok_or_else(|| {
        Error::internal(format!(
            "середній заробіток: оплата за договором {contract} не ділиться на {days} дн."
        ))
    })?;
    let per_day = c.as_unit(per_day, Unit::Money);
    let pay = rules::average_pay_t(c, &per_day, n, hundred);

    let amount = c.because(pay, || {
        let higher = match orders {
            Some(orders) => with_orders(r::TRIP_ORDERS_HIGHER, orders),
            None => Reason::new(r::TRIP_CONTRACT_HIGHER),
        };
        beside_contract(higher, contract, by_avg)
    });
    Ok(TripPay {
        amount,
        per_day: Some((Amount::new(contract.decimal() / Decimal::from(days)), None)),
        by_contract: true,
    })
}

/// What the average of the days of a trip has above its orders.
fn trip_above_orders_t(
    c: &mut Calc,
    emp: &Employee,
    part: (Period, NaiveDate, NaiveDate, u32),
    avg: &PaidAverage,
    (orders, by_average): (Amount, Val),
) -> TripPay {
    let amount = rest_above_orders_t(c, emp, part.0, (orders, by_average));

    let days = Decimal::from(part.3);
    let per_day = Amount::new(amount.decimal() / days);
    TripPay {
        amount,
        per_day: Some((per_day, rest_per_day_trace(emp, part, avg, orders))),
        by_contract: false,
    }
}

/// The average of the days less the orders of the trip.
fn rest_above_orders_t(
    c: &mut Calc,
    emp: &Employee,
    p: Period,
    (orders, by_average): (Amount, Val),
) -> Val {
    let (id, by_avg) = (emp.id, by_average.amount());
    let paid = c.amount("orders", orders, || {
        Source::register(ACCRUALS)
            .filter("employee", id)
            .filter("actionPeriod", p)
    });

    let rest = c.sub(&by_average, &paid);
    c.because(rest, || {
        with_orders(r::TRIP_ORDERS_BELOW, orders).param("byAverage", by_avg)
    })
}

/// The trace of what the average has above the orders, for a day: the cell `base` of the row.
fn rest_per_day_trace(
    emp: &Employee,
    (p, from, to, days): (Period, NaiveDate, NaiveDate, u32),
    avg: &PaidAverage,
    orders: Amount,
) -> Option<Trace> {
    let mut c = Calc::on();
    let n = c.days("days", i64::from(days), Source::calendar(from, to));
    let hundred = c.operand("percent", dec!(100), Unit::Percent, Source::Constant);
    let by_average = avg.pay_t(&mut c, &n, &hundred);
    let rest = rest_above_orders_t(&mut c, emp, p, (orders, by_average));

    let per_day = c.div(&rest, &n)?;
    let per_day = c.as_unit(per_day, Unit::Money);
    c.finish(rule::AVERAGE_PAY, &per_day)
}

/// What the payroll adds for the days of a trip besides its piece-rate orders.
struct TripPay {
    amount: Val,
    /// The pay per day when it is not the average, with its trace; the pay per day of the contract
    /// is an operand of the amount and has none.
    per_day: Option<(Amount, Option<Trace>)>,
    /// The pay by the terms of the contract, not by the average.
    by_contract: bool,
}

/// The average (and the contract it was compared with) in the note of the row.
fn note_of(trace: Option<&Trace>, avg: &PaidAverage) -> String {
    if let Some((orders, by_average, below)) = trace.and_then(rule::trip_orders) {
        let (orders, by_average) = (fmt_amount(orders), fmt_amount(by_average));
        return if below {
            format!(
                "доплата до середнього заробітку: {by_average} − {orders} за нарядами відрядження; {} (ч. 5 ст. 121 КЗпП)",
                avg.explain()
            )
        } else {
            format!(
                "оклад за ці дні; разом з нарядами відрядження ({orders}) — більше, ніж за середнім {by_average} ({}); ч. 5 ст. 121 КЗпП",
                avg.explain()
            )
        };
    }
    match trace.and_then(rule::trip_choice) {
        Some((contract, by_average)) => format!(
            "за умовами трудового договору (оклад за ці дні) {} — більше, ніж за середнім {} ({}); ч. 5 ст. 121 КЗпП: оплата не нижче середнього заробітку",
            fmt_amount(contract),
            fmt_amount(by_average),
            avg.explain()
        ),
        None => avg.explain(),
    }
}

/// The traces of a filled row.
fn traces_of(
    trace: Option<Trace>,
    daily: Option<Trace>,
    (from, to, days): (NaiveDate, NaiveDate, u32),
) -> crate::payroll::calc::salary::RowTraces {
    let mut traces: crate::payroll::calc::salary::RowTraces = Vec::new();
    traces.extend(trace.map(|t| ("amount", t)));
    traces.extend(daily.map(|t| ("base", t)));
    let mut d = Calc::on();
    let n = d.days("days", i64::from(days), Source::calendar(from, to));
    traces.extend(d.finish(rule::AVERAGE_PAY, &n).map(|t| ("days", t)));
    let mut d = Calc::on();
    let pc = d.operand("percent", dec!(100), Unit::Percent, Source::Constant);
    traces.extend(d.finish(rule::AVERAGE_PAY, &pc).map(|t| ("percent", t)));
    traces
}

/// «Оплата за середнім заробітком».
pub struct AveragePaymentType;

/// The fill of the form ([`DocumentType::fill`]) and the computation the check of a document paid
/// by an average repeats (`average_check`, `payroll.average_up_to_date`): one body over the
/// bounded reads.
pub(crate) fn compute(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &mut Document) -> Result<()> {
    let f = AveragePaymentHeader::F;
    doc.header.unset(f.working_days);
    doc.header.unset(f.avg_daily);
    doc.header.unset(f.amount);
    doc.header.unset(f.calculation);
    // A fill that computes nothing leaves no calculation stamp.
    average_stamp::clear(doc);
    let (Ok(Some(start)), Ok(Some(end))) =
        (doc.header.read(f.start_date), doc.header.read(f.end_date))
    else {
        return Ok(());
    };
    if end < start {
        return Ok(());
    }
    let cal = Calendar::load(ctx)?;
    let Some(emp) = load_employee_opt(ctx, doc)? else {
        let days: u32 = month_days(&cal, start, end).iter().map(|x| x.3).sum();
        doc.header
            .write(f.working_days, WorkingDays::new(i64::from(days)));
        return Ok(());
    };
    // Counts the days of the employee's schedule and averages over the days worked (Порядок № 100,
    // п. 8 абз. 1) for every reason, a business trip too, as the payroll pays it
    // ([`payroll_rows_t`]).
    let env = Env::load(ctx, doc.org)?;
    let tl = Timeline::load(ctx, &doc.org, &emp)?;
    let days = pay_days(&env, &emp, &tl, start, end)?;
    doc.header
        .write(f.working_days, WorkingDays::new(i64::from(days)));
    let sch = env.schedules(&emp.id)?;
    let schedule_day: &dyn Fn(NaiveDate) -> bool =
        &|d| sch.day(&env.cal, &emp, &tl, d).is_working();
    // Reads the history once for both the average over the employee's schedule and the average that
    // the open document warns by: the gaps in its base period and the fingerprint of the base (the
    // calculation stamp).
    let (avg, base, prints) = preview_inputs(ctx, doc, &emp, |i| {
        let avg = AverageInputs {
            schedule_day: Some(schedule_day),
            ..*i
        }
        .order_100_other(ctx, start)?
        .0
        .preliminary();
        let (warned, _) = i.order_100_other(ctx, start)?;
        let prints: Vec<_> = i.base_print(warned.average())?.into_iter().collect();
        Ok((avg, base_warnings(&warned), prints))
    })?;
    // The amount with its trace (rule `payroll.average_pay`): `average × working days`.
    let mut c = Calc::on();
    let n = c.days("days", i64::from(days), || {
        Source::field(f.working_days.name())
    });
    let hundred = c.operand("percent", dec!(100), Unit::Percent, Source::Constant);
    let v = avg.pay_t(&mut c, &n, &hundred);
    let amount = v.amount();
    let trace = c.finish(rule::AVERAGE_PAY, &v);
    let (daily, days, shown) = trace
        .as_ref()
        .map(crate::payroll::explain::average::pay_line)
        // saturate: an optional value that was not entered means none (0 / empty), as the form
        // shows it
        .unwrap_or((avg.day_rate().decimal(), Decimal::from(days), amount));
    doc.header.write(f.avg_daily, avg.daily);
    doc.header.write(f.amount, amount);
    // Shows the unrounded daily average so that the product gives the amount.
    doc.header.write(
        f.calculation,
        format!(
            "{}; {} × {} роб. дн. = {}",
            avg.explain(),
            crate::domain::text::fmt_exact(daily),
            days.normalize(),
            fmt_amount(shown)
        ),
    );
    let ex = ctx.explain();
    ex.put(|| Subject::field(f.amount.name()), trace);
    if ex.is_on() {
        ex.put(|| Subject::field(f.avg_daily.name()), avg.shown_trace());
    }
    doc.totals.write(AveragePaymentTotals::F.total, amount);
    // The last write: the stamp is of the document filled.
    average_stamp::put(
        doc,
        prints,
        CalcWarnings {
            base,
            ..CalcWarnings::default()
        },
    )
}

impl DocumentType for AveragePaymentType {
    fn meta(&self) -> DocumentTypeMeta {
        let f = AveragePaymentHeader::F;
        DocumentTypeMeta::of(
            doc_types::AVERAGE_PAYMENT,
            "Оплата за середнім заробітком",
            "Оплата за середнім заробітком",
        )
        .total_labels(&[total_labels::TOTAL])
        .number_prefix("СЗ-")
        .printable()
        .header_of::<AveragePaymentHeader>()
        // groups; the employee and the reason are the payment itself
        .facet(
            "Строки",
            &[
                f.start_date.name(),
                f.end_date.name(),
                f.working_days.name(),
            ],
        )
        .facet("Підстава", &[f.basis.name()])
        .facet(
            "Сума",
            &[f.avg_daily.name(), f.amount.name(), f.calculation.name()],
        )
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        compute(ctx, doc)
    }

    /// Why the sum is zero: no working day of the employee in the period.
    fn check(
        &self,
        _ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        let f = AveragePaymentHeader::F;
        if doc.header.read(f.working_days)? == Some(WorkingDays::new(0)) {
            out.notice(Notice::on(
                PayrollDocNotice::AveragePaymentNoWorkingDays,
                f.working_days.error(
                    "У цьому періоді немає робочих днів за графіком працівника, тож оплати за середнім заробітком немає. Перевірте дати й графік роботи; роботу у вихідний оформіть документом «Робота понад норму»",
                ),
            ));
        }
        Ok(())
    }

    /// Warns if the base period reaches months before the start of accounting that have no earnings
    /// (Порядок № 100, п. 2). The average reads the accruals of the base months (other documents),
    /// so this is a warning of the posting, not of the form.
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Commit || !out.shows_warnings() {
            return Ok(());
        }
        let f = AveragePaymentHeader::F;
        let Some(start) = doc.header.read(f.start_date)? else {
            return Ok(());
        };
        // If the fill stamp still holds, its warnings are used without a calculation.
        let base = match average_stamp::stamped(doc, |p| stamp_stands(ctx, doc, p))? {
            Some(w) => w.base,
            None => average_gap_warning(ctx, doc, f.avg_daily.name(), |i| {
                i.order_100_other(ctx, start).map(|x| base_warnings(&x.0))
            })?,
        };
        out.notices(crate::payroll::PayrollNotice::kept(base)?);
        Ok(())
    }

    fn post(&self, _ctx: &PostingCtx<'_>, _doc: &Document) -> Result<MovementSet> {
        // The pay is accrued by the monthly payroll of each month of the period.
        Ok(MovementSet::new())
    }
}

/// The warnings on `avgDaily` about the base period of the document's average, that is, its gaps.
/// The open document and the stamp of its fill report the same ones.
fn base_warnings(result: &AverageResult) -> Vec<FieldError> {
    result.gap_warnings(AveragePaymentHeader::F.avg_daily.name())
}

/// Invariants of pay at average earnings (`module_sdk_ledger::typed::DocInvariants`): the absence
/// is checked against the employment and the employee's other absences (`check_absence`, which is
/// shared with the vacation and leave documents and reads the document itself).
impl DocInvariants for AveragePayment {
    type Reading = DocDraft<AveragePayment>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        check_absence(ctx, &doc.doc, errors, true)
    }
}

/// Registers the document type and its print forms.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.document(AveragePaymentType)
        .place("hr", 57)
        .print(print::average_payment_order::AveragePaymentOrder)
        .typed::<AveragePayment>()
        .invariants();
}

/// An employee's average monthly earnings on `at`, from the accrual history before the moment of
/// `doc`: the limit of a damage recovery order (ч. 1 ст. 136 КЗпП). By Порядок № 100, п. 8
/// абз. 3–4, it is the daily average of the two months before the month of `at` × the average
/// number of working days in those months (the same amount as the severance pay on dismissal).
pub(crate) fn average_monthly_on(
    ctx: &dyn PostingReads,
    doc: &Document,
    employee: &Id,
    at: NaiveDate,
) -> Result<Amount> {
    let emp = Employee::load(ctx, employee)?;
    let (_, monthly) = preview_inputs(ctx, doc, &emp, |i| i.order_100_other(ctx, at))?;
    Ok(monthly)
}

/// Whether the fingerprints in the document's stamp still match the employee's current data
/// ([`AverageInputs::stands`], over the history the document reads, [`history_bound`]).
fn stamp_stands(
    ctx: &dyn PostingReads,
    doc: &Document,
    prints: &[serde_json::Value],
) -> Result<bool> {
    match doc.header.read(AveragePaymentHeader::F.employee)? {
        Some(e) => AverageInputs::stands(
            ctx,
            &doc.org,
            e,
            history_bound(doc),
            Some(AnyDocRef(doc.id)),
            prints,
        ),
        None => Ok(false),
    }
}
