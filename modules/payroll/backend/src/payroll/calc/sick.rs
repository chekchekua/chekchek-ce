//! Step 4 of the month: the sick pay of the sick leaves of the month ([`accrual_month`]). The first
//! days are at the employer's expense and the rest at the expense of the Pension Fund, split by
//! months of action, based on the daily average under Порядок № 1266 ([`crate::payroll::calc::average`]).

mod accrual_month;
mod rows;

pub(crate) use accrual_month::{accrual_month, accrual_month_of};
pub use rows::sick_rows_t;

use chrono::{Days, NaiveDate};
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kernel::trace::{Calc, DocRef, Reason, Source, Val, Value};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, TypedRow};

use crate::hr::Employee;
use crate::hr::Timeline;
use crate::hr::calendar_days;
use crate::hr::{AbsenceKind, Absences};
use crate::payroll::calc::Env;
use crate::payroll::calc::average::{self, Average, AverageInputs, AverageResult, PaidAverage};
use crate::payroll::calc::lighter_work;
use crate::payroll::documents::sick_leave::{SickCause, SickLeaveHeader};
use crate::payroll::domain::rules::average::avg_reasons as r;
use crate::payroll::model::rates;

/// The insured case a sick leave belongs to. Under Закон № 1105-XIV, ст. 15, the days paid by the
/// employer and the limits for care are counted for «перших п'яти днів тимчасової
/// непрацездатності», «за період», not by certificate. Under Порядок № 1266, п. 25, the base period
/// is the 12 months before the month «в якому настав страховий випадок».
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SickCase {
    /// The first day of the case: the start of the primary certificate, or of its first continuation
    /// in the program when the primary one is outside it ([`Self::outside`]).
    pub start: NaiveDate,
    /// The calendar days of the certificates before this one in the case (with the paid days
    /// entered for those outside the program).
    pub days_before: i64,
    /// The calendar days of earlier certificates that count against the care limit: those without
    /// an in-patient hospital stay (абз. 1, 2 ч. 3 ст. 15 Закону № 1105-XIV; наказ МОЗ № 1066,
    /// розд. III п. 8: «не може перевищувати 14 календарних днів в амбулаторних умовах»; Інструкція
    /// № 455, п. 3.8 — з урахуванням днів «до стаціонарного лікування»).
    pub care_days_before: i64,
    /// The first leave of the case in the program is itself a continuation: the leaves before it
    /// are not in the program, and this is what the accountant entered about them.
    pub outside: Option<OutsideCase>,
}

/// What a continuation says about the leaves of its case that are not in the program (they were
/// paid in another program): the base period and the first days of the case are theirs.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct OutsideCase {
    /// The daily average the primary leave was paid by, with the field it was entered in.
    pub daily: Option<(Exact, Source)>,
    /// The days already paid that count against the employer's first days or the limit of a care.
    pub paid_days: Option<i64>,
}

impl SickCase {
    /// The daily average of the case (п. 25 Порядку № 1266): the one entered from a primary leave
    /// outside the program, else that of the base period before the month of [`Self::start`].
    pub(crate) fn average(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        inputs: &AverageInputs<'_>,
        short_tenure: bool,
    ) -> Result<AverageResult> {
        match self.entered_daily() {
            Some((daily, source)) => Ok(AverageResult::Complete(Average::entered(
                *daily,
                source.clone(),
                self.start,
            ))),
            None => inputs.order_1266(ctx, self.start, short_tenure),
        }
    }

    /// The hire date with less than a calendar month of employment before the case (п. 27 Порядку
    /// № 1266). `None` when the average of the case was entered: its benefit was already assigned.
    pub(crate) fn hired_under_a_month(&self, timeline: &Timeline) -> Option<NaiveDate> {
        match self.entered_daily() {
            Some(_) => None,
            None => average::under_a_month(timeline, self.start),
        }
    }

    fn entered_daily(&self) -> Option<&(Exact, Source)> {
        self.outside.as_ref()?.daily.as_ref()
    }

    /// Whether the earlier leaves of the case took all its first days at the employer's expense.
    fn first_days_used(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        cause: &str,
    ) -> Result<bool> {
        let first = rates::sick_employer_days_for(ctx, self.start, cause)?;
        Ok(first > 0 && self.days_before >= first)
    }

    /// The days of this case's leave paid by the employer: the number of first days the norm set at
    /// the start of the case, less those the earlier leaves had (абз. 2 ч. 2 ст. 15 Закону
    /// № 1105-XIV: «перших п'яти днів тимчасової непрацездатності» refers to the case, not to a
    /// certificate). The document «Тимчасова непрацездатність» and the month's payroll share this
    /// function (the print reads the document).
    pub(crate) fn employer_days(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        cause: &str,
    ) -> Result<i64> {
        Ok((rates::sick_employer_days_for(ctx, self.start, cause)? - self.days_before).max(0))
    }
}

/// The flags of a sick leave that the payroll reads from its document (`SickLeaveHeader`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LeaveMarks {
    /// Графа 9 заяви-розрахунку: «продовження» — the leave continues an earlier one.
    pub continuation: bool,
    /// The flags that change the limit of care days.
    pub care: rates::CareMarks,
    /// What the leave says about the leaves of its case outside the program.
    pub outside: OutsideCase,
}

impl LeaveMarks {
    /// Reads the flags from a sick leave header. A blank flag means «not marked», because the
    /// fields default to `false`.
    pub(crate) fn of(header: &Row) -> Result<Self> {
        Self::read(header, || {
            Source::field(SickLeaveHeader::F.case_avg_daily.name())
        })
    }

    fn read(header: &Row, average: impl FnOnce() -> Source) -> Result<Self> {
        let f = SickLeaveHeader::F;
        Ok(Self {
            continuation: matches!(header.read(f.continuation)?, Some(true)),
            care: rates::CareMarks {
                child_inpatient: matches!(header.read(f.child_inpatient)?, Some(true)),
                child_chernobyl: matches!(header.read(f.child_chernobyl)?, Some(true)),
                care_exceptional: matches!(header.read(f.care_exceptional)?, Some(true)),
            },
            outside: OutsideCase {
                daily: header.read(f.case_avg_daily)?.map(|d| (d, average())),
                paid_days: header.read(f.case_paid_days)?,
            },
        })
    }

    /// The flags of the posted leave `doc`.
    fn of_doc(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Id) -> Result<Self> {
        let d = ctx.document(doc)?;
        Self::read(&d.header, || {
            Source::document_field(
                DocRef::new(d.id, d.doc_type.clone(), d.number.clone(), d.date),
                SickLeaveHeader::F.case_avg_daily.name(),
            )
        })
    }
}

/// The case of the employee `emp`'s leave `doc` of `cause` beginning on `from`. A continuation
/// joins the leave with the same cause that ends the day before it, then the one before that, as
/// long as each is itself a continuation. A primary leave starts its own case. When the first leave
/// found is still a continuation, the case began outside the program ([`SickCase::outside`]).
fn sick_case(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    absences: &Absences,
    (emp, doc): (&Id, &Id),
    (from, cause): (NaiveDate, &str),
    marks: &LeaveMarks,
) -> Result<SickCase> {
    let mut case = SickCase {
        start: from,
        days_before: 0,
        care_days_before: 0,
        outside: None,
    };
    let mut first = marks.clone();
    while first.continuation {
        let Some(a) = absences.of(emp).chain(absences.at_work_of(emp)).find(|a| {
            a.doc != *doc
                && a.kind == AbsenceKind::Sick
                && a.cause == cause
                && a.to + Days::new(1) == case.start
        }) else {
            let paid = match first.outside.paid_days {
                Some(days) => days.max(0),
                // Not entered: the document warns about it (`outside_case_warnings`).
                None => 0,
            };
            case.days_before += paid;
            case.care_days_before += paid;
            case.outside = Some(first.outside);
            break;
        };
        let days = i64::from(calendar_days(a.from, a.to));
        first = LeaveMarks::of_doc(ctx, &a.doc)?;
        case.days_before += days;
        if !first.care.child_inpatient {
            case.care_days_before += days;
        }
        case.start = a.from;
    }
    Ok(case)
}

/// What a sick leave pays: its case, the employer's days, the last day of the benefit (`None` if
/// not a single day) and whether the annual limit for seasonal or temporary work cut it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SickTerms {
    pub case: SickCase,
    pub employer_days: i64,
    /// The earlier leaves of the case took all the employer's first days.
    pub first_days_used: bool,
    pub paid_to: Option<NaiveDate>,
    pub year_limited: bool,
}

/// The days in the year of `from` that the Fund paid by the employee's posted leaves before `doc`,
/// for the causes covered by the limit for seasonal or temporary work, as their documents computed
/// them. The employer's first days are not «допомога» and do not count (абз. 1, 2, 4 ч. 2 ст. 22).
fn year_fund_days(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    absences: &Absences,
    (emp, doc): (&Id, &Id),
    from: NaiveDate,
) -> Result<i64> {
    let f = SickLeaveHeader::F;
    let (y0, y1) = (
        Period::of(from).year_start().first_day(),
        Period::of(from).year_end().last_day(),
    );
    let mut days = 0i64;
    for b in absences
        .of(emp)
        .filter(|b| b.doc != *doc && b.kind == AbsenceKind::Sick && b.from < from && b.to >= y0)
    {
        if rates::sick_seasonal_year_days(ctx, b.from, &b.cause)?.is_none() {
            continue;
        }
        let h = &ctx.document(&b.doc)?.header;
        let (Some(employer), Some(fund)) = (h.read(f.employer_days)?, h.read(f.pfu_days)?) else {
            continue;
        };
        if fund.get() <= 0 {
            continue;
        }
        let fund_from = dates::add_days(b.from, employer.get());
        let fund_to = dates::add_days(fund_from, fund.get() - 1);
        let (s, t) = (fund_from.max(y0), fund_to.min(y1));
        if s <= t {
            days += i64::from(calendar_days(s, t));
        }
    }
    Ok(days)
}

/// The first day of the insured case of the employee `emp`'s posted sick leave `doc` (from `from`,
/// of the cause `cause`). [`sick_rows_t`] takes the average of Порядок № 1266 as of this day (for a
/// continuation, the start of its primary leave), so the fill reads the accruals of the base period
/// of that day (`fact_months`).
pub(crate) fn case_start(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    absences: &Absences,
    (emp, doc): (&Id, &Id),
    (from, cause): (NaiveDate, &str),
) -> Result<NaiveDate> {
    let marks = LeaveMarks::of_doc(ctx, doc)?;
    Ok(sick_case(ctx, absences, (emp, doc), (from, cause), &marks)?.start)
}

/// The terms of the employee `emp`'s leave `doc` (`from..=to`, `cause`, its flags): the case (a
/// continuation), the employer's days of the case, the care limits of the case (ч. 3, 4 ст. 15
/// Закону № 1105-XIV, not counting the days in an in-patient hospital) and, until 31.12.2022, the
/// 75 days in a calendar year for seasonal or temporary work (абз. 4 ч. 2 ст. 22). They limit the
/// benefit of the Fund: the employer pays the first days beyond them, also when they are used up.
/// An illness and care of a child share one counter; the 14 days of a care stay and the days in an
/// in-patient hospital are within the 75. The document «Тимчасова непрацездатність» and the month's payroll share this function.
fn sick_terms(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    absences: &Absences,
    (emp, doc): (&Employee, &Id),
    ((from, to), cause): ((NaiveDate, NaiveDate), &str),
    marks: LeaveMarks,
) -> Result<SickTerms> {
    let case = sick_case(ctx, absences, (&emp.id, doc), (from, cause), &marks)?;
    let first_days_used = case.first_days_used(ctx, cause)?;
    let employer_days = case.employer_days(ctx, cause)?;
    let care_to =
        rates::sick_benefit_to(ctx, (from, to), cause, marks.care, case.care_days_before)?;
    let care_to = match care_to {
        Some(to) if cause == SickCause::LighterWork.code() => {
            lighter_work::paid_to(ctx, dates::add_days(from, -case.days_before), (from, to))?
        }
        other => other,
    };
    let mut terms = SickTerms {
        case,
        employer_days,
        first_days_used,
        paid_to: care_to,
        year_limited: false,
    };
    let (Some(care_to), true) = (care_to, emp.seasonal_or_temporary()) else {
        return Ok(terms);
    };
    let Some(limit) = rates::sick_seasonal_year_days(ctx, from, cause)? else {
        return Ok(terms);
    };
    let left = (limit - year_fund_days(ctx, absences, (&emp.id, doc), from)?).max(0);
    let payable = employer_days + left;
    if i64::from(calendar_days(from, care_to)) <= payable {
        return Ok(terms);
    }
    terms.paid_to = (payable > 0).then(|| dates::add_days(from, payable - 1));
    terms.year_limited = true;
    Ok(terms)
}

/// [`sick_terms`] of the leave `doc` before it is posted (the document «Тимчасова
/// непрацездатність»): the posted leaves of the organization are read only when a continuation or
/// the annual limit needs them.
pub(crate) fn sick_terms_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    emp: &Employee,
    ((from, to), cause): ((NaiveDate, NaiveDate), &str),
) -> Result<SickTerms> {
    let marks = LeaveMarks::of(&doc.header)?;
    let year =
        emp.seasonal_or_temporary() && rates::sick_seasonal_year_days(ctx, from, cause)?.is_some();
    let absences = if marks.continuation || year {
        Absences::load_of(ctx, &doc.org, &[emp.id], Some(AnyDocRef(doc.id)))?
    } else {
        Absences::default()
    };
    sick_terms(ctx, &absences, (emp, &doc.id), ((from, to), cause), marks)
}

/// The insured case of the employee `emp`'s leave `doc` beginning on `start`, before it is posted
/// (the document «Тимчасова непрацездатність» and its print). A continuation reads the
/// organization's posted leaves; a primary leave starts its own case.
pub(crate) fn sick_case_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    emp: &Id,
    (start, cause): (NaiveDate, &str),
) -> Result<SickCase> {
    let marks = LeaveMarks::of(&doc.header)?;
    let absences = if marks.continuation {
        Absences::load_of(ctx, &doc.org, &[*emp], Some(AnyDocRef(doc.id)))?
    } else {
        Absences::default()
    };
    sick_case(ctx, &absences, (emp, &doc.id), (start, cause), &marks)
}

/// The parameter names of the reasons about the days of a leave (their texts: `explain/average.rs`).
const CARE_DAYS: &str = "days";
const CARE_CAUSE: &str = "cause";
const CARE_UNPAID: &str = "unpaid";

/// The trace reason for the limit of care days (ч. 3, 4 ст. 15 Закону № 1105-XIV): `days` are paid,
/// `unpaid` are not. The document and the month's payroll share this builder.
pub(crate) fn care_days_limit_reason(days: i64, cause: &str, unpaid: i64) -> Reason {
    Reason::new(r::SICK_CARE_DAYS_LIMIT)
        .param(CARE_DAYS, Value::days(days))
        .param(CARE_CAUSE, Value::text(cause))
        .param(CARE_UNPAID, Value::days(unpaid))
}

/// The trace reason of a leave without days at the employer's expense: the earlier leaves of the
/// case took them, or the cause has none. The document and the month's payroll share this builder.
pub(crate) fn fund_first_day_reason(first_days_used: bool, cause: &str) -> Reason {
    if first_days_used {
        Reason::new(r::SICK_FIRST_DAYS_USED)
    } else {
        Reason::new(r::SICK_FUND_FROM_FIRST_DAY).param(CARE_CAUSE, Value::text(cause))
    }
}

/// The self-isolation percentage of the sick leave of `a`, with its source
/// ([`crate::payroll::documents::sick_leave::isolation_pay`]); `None` means the percentage by
/// tenure.
fn isolation_of(
    env: &Env<'_>,
    emp: &Employee,
    doc: &Id,
    cause: &str,
    from: chrono::NaiveDate,
) -> Result<Option<(module_sdk_ledger::kernel::Percent, Source)>> {
    use crate::payroll::documents::sick_leave::{IsolationPay, SickCause, SickLeaveHeader};
    if cause != SickCause::Quarantine.code() {
        return Ok(None);
    }
    let profession = match env.ctx.document_opt(doc)? {
        Some(d) => d.header.read(SickLeaveHeader::F.isolation_profession)?,
        None => None,
    };
    Ok(
        match crate::payroll::documents::sick_leave::isolation_pay(
            env.ctx,
            Some(emp),
            from,
            cause,
            profession,
        )? {
            IsolationPay::Percent {
                percent, source, ..
            } => Some((percent, source)),
            IsolationPay::Tenure | IsolationPay::NoQuarantine { .. } => None,
        },
    )
}

/// The calendar days of `from..=to`.
fn days_of((from, to): (NaiveDate, NaiveDate)) -> i64 {
    i64::from(calendar_days(from, to))
}

/// The amount of `days` days at `percent` % by the average, as [`crate::payroll::calc::average::Average::pay_t`] computes it,
/// without a trace.
fn pay_of(avg: &PaidAverage, days: i64, percent: module_sdk_ledger::kernel::Percent) -> Amount {
    let mut off = Calc::off();
    let n = off.days("days", days, Source::Input);
    let p = off.percent("percent", percent.value(), Source::Input);
    avg.pay_t(&mut off, &n, &p).amount()
}

/// The amount of month part `i` of one payer of a sick leave (the employer or the Pension Fund)
/// whose days `parts` (`from..=to` of every month, in order) fall in several months, with its trace
/// (rule `payroll.sick_pay`). `days` is the number of days of part `i` (the operand `days`),
/// `percent` is the payment percentage. The document «Тимчасова непрацездатність» and the month's
/// payroll share the rule: the benefit is one calculation for all the days, and only the final
/// money amount is rounded. When it is split between months, one month gets the amount by the exact
/// calculation and the other the rest up to the total of the benefit:
///
/// * a part that is the only month, and every part but the last:
///   `round2(average × days × percent / 100)` from the unrounded daily average;
/// * the last part takes the rest: `round2(average × allDays × percent / 100) − otherMonths`, the
///   amount for all the payer's days rounded once, less the parts before it.
///
/// The monthly caps (ч. 3 ст. 17 Закону № 1105-XIV: the maximum base, a specialist of a Дія Сіті
/// resident) apply to the part afterwards.
pub(crate) fn month_part_t(
    c: &mut Calc,
    avg: &PaidAverage,
    parts: &[(NaiveDate, NaiveDate)],
    i: usize,
    days: &Val,
    percent: &Val,
) -> Val {
    if i + 1 < parts.len() || parts.len() <= 1 {
        return avg.pay_t(c, days, percent);
    }
    let all: i64 = parts.iter().copied().map(days_of).sum();
    let (first, last) = (parts[0].0, parts[i].1);
    let n = c.days("allDays", all, || Source::calendar(first, last));
    let total = avg.pay_t(c, &n, percent);
    let pct = Percent::new(percent.decimal());
    let other: Amount = parts[..i]
        .iter()
        .map(|p| pay_of(avg, days_of(*p), pct))
        .sum();
    let o = c.amount("otherMonths", other, Source::Input);
    let rest = c.sub(&total, &o);
    let t = total.amount();
    c.note(|| {
        Reason::new(r::SICK_LAST_PART_REST).param(
            crate::payroll::domain::rules::average::benefit_params::TOTAL,
            t,
        )
    });
    rest
}
