//! The benefit of a temporary transfer to a lighter, lower-paid work (cause `LIGHTER_WORK` of
//! `payroll.sick_leave`).
//!
//! Закон № 1105-XIV, ч. 8 ст. 15: «допомога по тимчасовій непрацездатності з першого дня за час такої
//! роботи, але не більш як за два місяці. Така допомога обчислюється за загальними правилами, але
//! надається в розмірі, який разом із заробітною платою за тимчасово виконувану роботу не може
//! перевищувати суму заробітної плати особи до часу переведення». The employee works, so the days are
//! not an absence ([`crate::hr::Absences`] keeps such leaves apart) and the employer has no first
//! days.
//!
//! The benefit of a month needs the wages of its days for the lighter work ([`parts`]), so it is
//! accrued by the payroll of a later month ([`accrual_month`], [`rows_t`]); the sick leave computes it
//! ([`crate::payroll::documents::sick_leave::lighter`]).

use std::collections::BTreeSet;

use chrono::NaiveDate;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kernel::trace::{Calc, DocRef, Source, Val};
use module_sdk_ledger::kernel::{Exact, Percent, Rounding, WorkingDays};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, TypedRow};

use super::{AccrualRow, Env, PayrollDocs, accrual_rows};
use crate::hr::{Employee, Timeline, days, split_by_month};
use crate::payroll::calc::salary::{RowTraces, calc_of};
use crate::payroll::documents::sick_leave::{LighterWorkLine, SickLeaveHeader, SickLeaveTables};
use crate::payroll::domain::rules::average::daily_share;
use crate::payroll::explain::average as rule;
use crate::payroll::model::catalogs::accrual_kind::{AccrualKind, Method, kind_codes};
use crate::payroll::model::norms::SICK_LIGHTER_WORK_MONTHS;

/// The last paid day of a leave `from..=to` whose case began on `start`: «не більш як за два місяці»
/// from the transfer. `None` when the two months are over before the leave, or for a case before the
/// norm of the program ([`SICK_LIGHTER_WORK_MONTHS`]).
pub(crate) fn paid_to(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    start: NaiveDate,
    (from, to): (NaiveDate, NaiveDate),
) -> Result<Option<NaiveDate>> {
    let Some(months) = SICK_LIGHTER_WORK_MONTHS.on(ctx, start)? else {
        return Ok(None);
    };
    let last = match start.checked_add_months(chrono::Months::new(months)) {
        Some(end) => dates::prev_day(end).min(to),
        // The calendar ends before the term does.
        None => to,
    };
    Ok((last >= from).then_some(last))
}

/// The month whose payroll accrues the benefit of a leave that ends on `to`, dated `date`: after the
/// wages of its last month, not before the certificate is received.
pub(crate) fn accrual_month(to: NaiveDate, date: NaiveDate) -> Period {
    Period::of(to).next().max(Period::of(date))
}

/// The lighter work in a calendar month.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LighterPart {
    pub month: Period,
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// The calendar days without those of an absence (the benefit is «за час такої роботи»).
    pub days: i64,
    /// The wages for these days; `None` while the payroll of the month is not posted.
    pub wages: Option<Amount>,
}

/// The lighter work of `emp` on `from..=to` by months, with the wages the payrolls dated not later
/// than `doc` accrued for its days.
pub(crate) fn parts(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    emp: &Employee,
    (from, to): (NaiveDate, NaiveDate),
) -> Result<Vec<LighterPart>> {
    let env = Env::load(ctx, doc.org)?;
    let tl = Timeline::load(ctx, &doc.org, emp)?;
    let absences = env.absences(&emp.id)?;
    let schedules = env.schedules(&emp.id)?;
    let present = |d: NaiveDate| !absences.of(&emp.id).any(|a| a.from <= d && d <= a.to);
    let worked = |d: NaiveDate| present(d) && schedules.day(&env.cal, emp, &tl, d).is_working();
    let rows = wage_rows(&env, doc, emp, Period::of(from))?;
    Ok(split_by_month(from, to)
        .into_iter()
        .map(|(month, from, to)| {
            let of_month: Vec<&AccrualRow> = rows.iter().filter(|r| r.action == month).collect();
            let idle = !days(from, to).any(worked);
            let wages = of_month
                .iter()
                .map(|r| wages_within(r, (from, to), &worked))
                .sum();
            LighterPart {
                month,
                from,
                to,
                days: count(days(from, to).filter(|d| present(*d))),
                wages: (idle || !of_month.is_empty()).then_some(wages),
            }
        })
        .collect())
}

/// The rows of the wages of `emp` from month `from` in the posted payrolls and dismissals.
fn wage_rows(
    env: &Env<'_>,
    doc: &Document,
    emp: &Employee,
    from: Period,
) -> Result<Vec<AccrualRow>> {
    let docs = PayrollDocs::load_from(env.ctx, &doc.org, from, None)?;
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for (p, ids) in docs.by_period.iter().chain(&docs.dismissals) {
        for id in ids.iter().filter(|id| seen.insert(**id)) {
            let d = env.ctx.document(id)?;
            if d.date > doc.date {
                continue;
            }
            for r in accrual_rows(&d, *p)? {
                if r.employee == emp.id && is_wage(env.kinds.require(&r.kind)?) {
                    out.push(r);
                }
            }
        }
    }
    Ok(out)
}

/// «заробітна плата за тимчасово виконувану роботу»: the pay for the work with its bonuses and
/// indexation (ст. 2 Закону «Про оплату праці»), not the pay of the days not worked.
fn is_wage(kind: &AccrualKind) -> bool {
    match kind.method {
        Method::Salary
        | Method::Topup
        | Method::Retro
        | Method::Indexation
        | Method::Overtime
        | Method::Night
        | Method::Evening
        | Method::Weekend
        | Method::Idle
        | Method::Allowance
        | Method::PieceWork => true,
        // A bonus is in the average of the sick pay, a material aid is not.
        Method::Manual => kind.avg1266,
        Method::Vacation
        | Method::SickEmployer
        | Method::SickPfu
        | Method::Compensation
        | Method::Benefit
        | Method::AdvanceOffset
        | Method::Maternity
        | Method::Gph
        | Method::AverageOther
        | Method::Severance
        | Method::DelayCompensation
        | Method::ForcedAbsence
        | Method::LowerPaidDifference => false,
    }
}

/// The part of the row for the days of `span`: by the working days of the period the row pays (its
/// dates, the period of the bonus, else its month).
fn wages_within(
    r: &AccrualRow,
    span: (NaiveDate, NaiveDate),
    worked: &impl Fn(NaiveDate) -> bool,
) -> Amount {
    let from = r
        .bonus_from
        .or(r.from)
        .unwrap_or_else(|| r.action.first_day());
    let to = r.bonus_to.or(r.to).unwrap_or_else(|| r.action.last_day());
    let all = count(days(from, to).filter(|d| worked(*d)));
    let within = count(days(from.max(span.0), to.min(span.1)).filter(|d| worked(*d)));

    match Exact::from(r.amount).share_of(WorkingDays::new(within), WorkingDays::new(all)) {
        Some(part) if within < all => part.round(Rounding::Kopeck),
        // Also a row of a period without a working day: it is of the days it names.
        _ if to < span.0 || span.1 < from => Amount::ZERO,
        _ => r.amount,
    }
}

fn count(days: impl Iterator<Item = NaiveDate>) -> i64 {
    days.map(|_| 1).sum()
}

/// The rows of the leaves of a lighter work accrued in month `p` ([`accrual_month`]), as their
/// documents computed them, with the traces while `on`.
pub(crate) fn rows_t(
    env: &Env<'_>,
    emp: &Employee,
    p: Period,
    on: bool,
) -> Result<Vec<(AccrualRow, RowTraces)>> {
    let absences = env.absences(&emp.id)?;
    let mut out = Vec::new();
    for leave in absences.at_work_of(&emp.id) {
        let doc = env.ctx.document(&leave.doc)?;
        if accrual_month(leave.to, doc.date) != p {
            continue;
        }
        let kind = env.kinds.by_code(kind_codes::SICK_PFU)?.id;
        let percent = match doc.header.read(SickLeaveHeader::F.percent)? {
            Some(band) => Some(Percent::from(band.pay_percent(env.ctx, leave.from)?)),
            None => None,
        };
        let table = SickLeaveTables::F.lighter_work;
        for (i, line) in doc.rows(table.name()).iter().enumerate() {
            let f = LighterWorkLine::F;
            let (Some(month), Some(amount)) = (line.read(f.month)?, line.read(f.amount)?) else {
                continue;
            };
            if amount.is_zero() {
                continue;
            }
            let mut row = AccrualRow::new(emp.reference(), Ref::new(kind), month, amount);
            row.from = line.read(f.from)?;
            row.to = line.read(f.to)?;
            row.days = line.read_req(f.days)?;
            row.percent = percent;
            row.base = percent.map(|p| daily_share(amount, row.days, p));
            row.source = Some(leave.doc);
            row.note = format!(
                "Лікарняний {} ({}–{}), легша робота: допомога разом із зарплатою не перевищує попередньої",
                leave.number,
                module_sdk_ledger::kernel::format_date_ua(leave.from),
                module_sdk_ledger::kernel::format_date_ua(leave.to),
            );
            let of_leave = |path: &str| {
                Source::document_field(
                    DocRef::new(doc.id, doc.doc_type.clone(), doc.number.clone(), doc.date),
                    path,
                )
            };
            let of_line = |field: &str| of_leave(&format!("{}/{i}/{field}", table.name()));
            let mut traces = RowTraces::new();
            let mut cell = |name: &'static str, make: &dyn Fn(&mut Calc) -> Val| {
                let mut c = calc_of(on);
                let v = make(&mut c);
                traces.extend(c.finish(rule::SICK_PAY, &v).map(|t| (name, t)));
            };
            cell("amount", &|c| {
                c.amount("leaveAmount", amount, || of_line(f.amount.name()))
            });
            cell("days", &|c| {
                c.days("days", row.days, || of_line(f.days.name()))
            });
            if let Some(percent) = row.percent {
                cell("percent", &|c| {
                    c.percent("percent", percent.value(), || {
                        of_leave(SickLeaveHeader::F.percent.name())
                    })
                });
            }
            if let Some(base) = row.base {
                cell("base", &|c| c.amount("dayShare", base, Source::Input));
            }
            out.push((row, traces));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    /// The payroll of the month after the leave, or of the month it is dated in when later.
    #[test]
    fn the_benefit_is_accrued_after_the_wages_of_the_last_month() {
        let month = |y, m| Period::of(d(y, m, 1));
        assert_eq!(
            accrual_month(d(2026, 4, 30), d(2026, 4, 30)),
            month(2026, 5)
        );
        assert_eq!(accrual_month(d(2026, 4, 30), d(2026, 5, 4)), month(2026, 5));
        assert_eq!(accrual_month(d(2026, 4, 30), d(2026, 7, 1)), month(2026, 7));
        assert_eq!(
            accrual_month(d(2026, 12, 31), d(2026, 12, 31)),
            month(2027, 1)
        );
    }
}
