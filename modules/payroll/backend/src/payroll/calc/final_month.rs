//! The pay of the month that a dismissal accrues itself (`accrueSalary` of `hr.dismissal`).
//!
//! КЗпП ч. 1 ст. 116: «При звільненні працівника виплата всіх сум, що належать йому від
//! підприємства, … провадиться в день звільнення». So the order accrues the salary of the days of
//! its month up to the last working day, the allowances, the indexation, the top-up to the minimum
//! wage and the bonuses of the orders, with the calculation of the monthly payroll
//! ([`super::MonthFill`]) on an employment that ends on that day.
//!
//! A day of the month is accrued by one document. The payroll of the month and the first half leave
//! out the days of a posted dismissal ([`accrued_rows`], [`covers`]), a dismissal posted after them
//! leaves out theirs, and a row that repeats such days is refused ([`twice`]). The same holds for a
//! row of a source document (a piece-rate order): one document accrues it ([`accrued_from`]). The
//! recalculation of past months counts these dismissals among the documents of the salary
//! ([`super::PayrollDocs::ids`]).
//!
//! The order is the last payment, so it also recalculates the taxes of the month with the social tax
//! benefit ([`super::taxes::recalculate_last_payment`]).
//!
//! What stays with the payroll of the month: the ESV (by months of action), the sick pay and the maternity benefit (paid in the term after
//! they are granted, ч. 2 ст. 24 Закону № 1105-XIV), and the whole month when the vacation pay of
//! the days granted in advance is reversed (its limit is a share of the wages of the month).

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::document::party_pass;
use module_sdk_ledger::explain::Subject;
use module_sdk_ledger::kernel::trace::{Calc, Source, Trace, Val};
use module_sdk_ledger::norms::keys;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, TypedRow};

use super::{
    AccrualRow, Env, MonthFill, PayrollDocs, T_ACCRUALS, accrual_rows, apply_exempt_limits,
    indexation, rates, rebuild_topups, round_rows,
};
use crate::hr::{DismissalHeader, Employee, Timeline};
use crate::payroll::calc::late::Late;
use crate::payroll::calc::rows::advance_offsets;
use crate::payroll::calc::salary::salary_weeks_not_stated;
use crate::payroll::calc::topup::put_row_traces;
use crate::payroll::documents::interim::{self, ADVANCE_DOC};
use crate::payroll::documents::payroll_accrual::model::AccrualLine;
#[cfg(doc)]
use crate::payroll::documents::piece_work;
use crate::payroll::documents::piece_work::{past_work, posted_days};
use crate::payroll::documents::salary_advance::above_month::above_the_month;
use crate::payroll::explain::indexation::INDEXATION;
use crate::payroll::explain::salary as rule;
use crate::payroll::model::catalogs::accrual_kind::Method;
use crate::payroll::model::norms as payroll_norms;
use crate::payroll::rules::notices::PayrollDocNotice as N;

/// The rows a dismissal accrues for its month, with the traces of their cells.
#[derive(Debug, Default)]
pub(crate) struct FinalMonth {
    pub rows: Vec<AccrualRow>,
    /// By the place of the row in [`FinalMonth::rows`]: the dismissal puts them first in its table.
    pub traces: Vec<(Subject, Option<Trace>)>,
}

/// The pay of the month of `last`, the last working day of `emp`, for the dismissal `doc`.
pub(crate) fn final_month(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    emp: &Employee,
    last: NaiveDate,
) -> Result<FinalMonth> {
    let p = Period::of(last);
    let env = Env::load(ctx, doc.org)?;
    let on = ctx.explain().is_on();
    // Without the record of this very order: it may be posted already, with another day.
    let tl = Timeline::load_excluding(ctx, &doc.org, emp, Some(AnyDocRef(doc.id)))?.ending_on(last);
    let filled = party_pass::grouped_by_party(ctx, &doc.org, &[emp.id], || {
        MonthFill::load_t(&env, p, doc, on)?.employee_on(&env, emp, &tl)
    })?;
    let filled = posted_days::keep(&env, &doc.id, p, filled)?;
    if filled.is_empty() {
        return Ok(FinalMonth::default());
    }

    // The steps of the monthly payroll that depend on the whole set of rows (`super::recompute`),
    // on a copy that holds the rows of the month alone.
    let mut month = doc.clone();
    month.tables.insert(
        T_ACCRUALS.to_string(),
        filled.iter().map(|(r, _)| r.to_row()).collect(),
    );
    let mut traces = Vec::new();
    for (i, (row, cells)) in filled.into_iter().enumerate() {
        // The salary itself is explained by the cells of its row (`put_row_traces`).
        let salary = env.kinds.require(&row.kind)?.method == Method::Salary;
        for (field, trace) in cells {
            if !(salary && field == "amount") {
                traces.push((Subject::cell(T_ACCRUALS, i, field), Some(trace)));
            }
        }
    }
    round_rows(&env, &mut month, p)?;
    let indexed = indexation::rebuild(&env, &mut month, p)?;
    let min_wage = rates::min_wage(ctx, p.first_day())?;
    rebuild_topups(&env, &mut month, p, min_wage)?;
    apply_exempt_limits(&env, &mut month, p)?;
    put_row_traces(ctx.explain(), &env, &mut month, p, min_wage)?;
    indexed.put(ctx.explain(), &month)?;
    let rows = accrual_rows(&month, p)?;
    traces.extend(recomputed_cells(&env, &rows, p, min_wage)?);
    Ok(FinalMonth { rows, traces })
}

/// The traces of the cells of the rows that the steps of the month build (the indexation, the
/// top-up, the offset of the first half), besides their amounts: the operands of the amount.
fn recomputed_cells(
    env: &Env<'_>,
    rows: &[AccrualRow],
    p: Period,
    min_wage: Amount,
) -> Result<Vec<(Subject, Option<Trace>)>> {
    let mut out = Vec::new();
    if !env.ctx.explain().is_on() {
        return Ok(out);
    }
    for (i, row) in rows.iter().enumerate() {
        let mut cell = |field: &'static str, rule, make: &dyn Fn(&mut Calc) -> Val| {
            let mut c = Calc::on();
            let v = make(&mut c);
            out.push((Subject::cell(T_ACCRUALS, i, field), c.finish(rule, &v)));
        };
        let method = env.kinds.require(&row.kind)?.method;
        if method == Method::Topup {
            if let Some(base) = row.base {
                let (code, source) = if base == min_wage {
                    let source = payroll_norms::source(env.ctx, keys::MIN_WAGE, p.first_day());
                    ("minWage", source)
                } else {
                    let key = payroll_norms::MIN_WAGE_HOURLY;
                    let source = payroll_norms::source(env.ctx, key, p.first_day());
                    ("minWageHourly", source)
                };
                cell("base", rule::MIN_WAGE_TOPUP, &|c| {
                    c.amount(code, base, || source.clone())
                });
            }
            cell("days", rule::MIN_WAGE_TOPUP, &|c| {
                c.days("days", row.days, Source::Input)
            });
            if let Some(norm) = row.norm_days {
                cell("normDays", rule::MIN_WAGE_TOPUP, &|c| {
                    c.days("normDays", i64::from(norm), || {
                        Source::calendar(p.first_day(), p.last_day())
                    })
                });
            }
        } else if method == Method::Indexation {
            if let Some(base) = row.base {
                cell("base", INDEXATION, &|c| {
                    c.amount("indexed", base, Source::Input)
                });
            }
            if let Some(percent) = row.percent {
                cell("percent", INDEXATION, &|c| {
                    c.percent("growth", percent.value(), Source::Input)
                });
            }
        } else if method == Method::AdvanceOffset {
            cell("days", rule::ADVANCE_OFFSET, &|c| {
                c.days("firstHalfDays", row.days, Source::Input)
            });
        }
    }
    Ok(out)
}

/// Whether the row `accrued` of another document has the days of `row`: the same employee, kind and
/// month, and no later day in `row` (a person hired again in the month has later days).
pub(crate) fn covers(accrued: &AccrualRow, row: &AccrualRow) -> bool {
    accrued.employee == row.employee
        && accrued.kind == row.kind
        && accrued.action == row.action
        && match (accrued.to, row.to) {
            (Some(a), Some(r)) => a >= r,
            _ => true,
        }
}

/// The rows of month `p` that hold its time (the rows without a source document and the piece-rate
/// row that carries the days worked) in the posted `docs` that pay the whole month or its end: the
/// payroll of the month and the dismissals.
pub(crate) fn accrued_rows(
    env: &Env<'_>,
    docs: &PayrollDocs,
    p: Period,
) -> Result<Vec<AccrualRow>> {
    let mut out = dismissal_rows(env, docs, p)?;
    for id in docs.by_period.get(&p).into_iter().flatten() {
        out.extend(own_rows(env, &env.ctx.document(id)?, p)?);
    }
    Ok(out)
}

/// [`accrued_rows`] of the dismissals alone.
pub(crate) fn dismissal_rows(
    env: &Env<'_>,
    docs: &PayrollDocs,
    p: Period,
) -> Result<Vec<AccrualRow>> {
    let mut out = Vec::new();
    for id in docs.dismissals.get(&p).into_iter().flatten() {
        out.extend(own_rows(env, &env.ctx.document(id)?, p)?);
    }
    Ok(out)
}

fn own_rows(env: &Env<'_>, doc: &Document, p: Period) -> Result<Vec<AccrualRow>> {
    Ok(accrual_rows(doc, p)?
        .into_iter()
        .filter(|r| r.action == p && (r.source.is_none() || carries_piece_time(env, r)))
        .collect())
}

/// Whether `row` is the piece-rate row with the days worked in the month
/// ([`piece_work::carry_time`]).
pub(crate) fn carries_piece_time(env: &Env<'_>, row: &AccrualRow) -> bool {
    row.norm_days.is_some()
        && env
            .kinds
            .get(&row.kind)
            .is_some_and(|k| k.method == Method::PieceWork)
}

/// The title of the document among the posted `ids` that has accrued `row` of month `p` by the same
/// source document; `None` for a row without one.
pub(crate) fn accrued_from(
    env: &Env<'_>,
    ids: &[Id],
    p: Period,
    row: &AccrualRow,
) -> Result<Option<String>> {
    if row.source.is_none() || row.action != p {
        return Ok(None);
    }
    for id in ids {
        let same = accrual_rows(&env.ctx.document(id)?, p)?.iter().any(|r| {
            r.employee == row.employee
                && r.kind == row.kind
                && r.action == p
                && r.source == row.source
                // A row of the other sign corrects the accrual, it does not repeat it.
                && r.amount.is_negative() == row.amount.is_negative()
        });
        if same {
            return Ok(Some(title_of(env, id)?));
        }
    }
    Ok(None)
}

/// Whether a dismissal of `docs` has accrued `row` by the same source document.
pub(crate) fn dismissal_accrued(
    env: &Env<'_>,
    docs: &PayrollDocs,
    p: Period,
    row: &AccrualRow,
) -> Result<bool> {
    Ok(accrued_from(env, &of_month(&docs.dismissals, p), p, row)?.is_some())
}

/// The title of the document `id`.
pub(crate) fn title_of(env: &Env<'_>, id: &Id) -> Result<String> {
    env.ctx
        .document_title(id)?
        .ok_or_else(|| Error::not_found("document", *id, format!("Документ {id} не знайдено")))
}

/// The title of the posted document that has the salary of `employee` for the days of the month up
/// to `last`: the payroll of the month or another dismissal, not `doc`.
pub(crate) fn salary_accrued_by(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    employee: Id,
    last: NaiveDate,
) -> Result<Option<String>> {
    let p = Period::of(last);
    let env = Env::load(ctx, doc.org)?;
    let docs = PayrollDocs::load_from(ctx, &doc.org, p, Some(AnyDocRef(doc.id)))?;
    salary_in(&env, &docs, p, employee, Some(last))
}

/// The posted documents of month `p` in `m`.
fn of_month(m: &BTreeMap<Period, Vec<Id>>, p: Period) -> Vec<Id> {
    m.get(&p).into_iter().flatten().copied().collect()
}

/// The title of the document of `docs` whose salary rows cover the days up to `last`, or of the
/// payroll of the month with the time of a piece worker.
fn salary_in(
    env: &Env<'_>,
    docs: &PayrollDocs,
    p: Period,
    employee: Id,
    last: Option<NaiveDate>,
) -> Result<Option<String>> {
    let whole = of_month(&docs.by_period, p)
        .into_iter()
        .map(|id| (id, true));
    let settled = of_month(&docs.dismissals, p)
        .into_iter()
        .map(|id| (id, false));
    for (id, whole_month) in whole.chain(settled) {
        let found = env.ctx.document(&id)?;
        for r in own_rows(env, &found, p)? {
            if r.employee != employee {
                continue;
            }
            let has_days = match env.kinds.require(&r.kind)?.method {
                Method::Salary => match (r.to, last) {
                    (Some(to), Some(last)) => to >= last,
                    _ => true,
                },
                // The date of the row is that of the order, not the last day paid.
                Method::PieceWork => whole_month,
                Method::Vacation
                | Method::SickEmployer
                | Method::SickPfu
                | Method::Compensation
                | Method::Topup
                | Method::Retro
                | Method::Benefit
                | Method::AdvanceOffset
                | Method::Indexation
                | Method::Maternity
                | Method::Gph
                | Method::Overtime
                | Method::Night
                | Method::Evening
                | Method::Weekend
                | Method::AverageOther
                | Method::Severance
                | Method::Idle
                | Method::Allowance
                | Method::Manual
                | Method::DelayCompensation
                | Method::ForcedAbsence
                | Method::LowerPaidDifference => false,
            };
            if has_days {
                return Ok(Some(title_of(env, &id)?));
            }
        }
    }
    Ok(None)
}

/// The errors of the rows of `doc` (the payroll of month `p` or of its first half) that a posted
/// dismissal has accrued, by the days of the salary or by the source document: a draft filled
/// before the dismissal, a row typed by hand.
pub(crate) fn twice(env: &Env<'_>, doc: &Document, p: Period) -> Result<Vec<FieldError>> {
    let mut docs = PayrollDocs::load_from(env.ctx, &doc.org, p, Some(AnyDocRef(doc.id)))?;
    docs.by_period.clear();
    let dismissals = of_month(&docs.dismissals, p);
    if dismissals.is_empty() {
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    for (i, row) in doc.rows(T_ACCRUALS).iter().enumerate() {
        let Some(r) = AccrualRow::from_row(row, p)? else {
            continue;
        };
        let Some(kind) = env.kinds.get(&r.kind).filter(|_| r.action == p) else {
            continue;
        };
        let (what, title) = if r.source.is_some() {
            let title = accrued_from(env, &dismissals, p, &r)?;
            ("Суму за тим самим документом-підставою", title)
        } else if kind.method == Method::Salary {
            let title = salary_in(env, &docs, p, r.employee, r.to)?;
            ("Оклад за ці дні", title)
        } else {
            continue;
        };
        if let Some(title) = title {
            out.push(FieldError::new(
                format!("{T_ACCRUALS}[{i}].{}", AccrualLine::F.kind.name()),
                format!(
                    "{what} вже нараховано документом «{title}»: приберіть рядок або виконайте «Заповнити»"
                ),
            ));
        }
    }
    Ok(out)
}

/// The warnings, at `field` of the dismissal `doc`, about the pay of its month: it is less than the
/// first half ([`above_the_month`]), the salary is of a longer week with no statement of the week
/// it is set for ([`salary_weeks_not_stated`]).
pub(crate) fn final_month_notices(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    last: NaiveDate,
    field: &str,
) -> Result<Vec<Notice>> {
    let p = Period::of(last);
    let env = Env::load(ctx, doc.org)?;
    let rows = accrual_rows(doc, p)?;
    let employees = rows.iter().map(|r| r.employee).collect();
    let above = above_the_month(&env, p, &rows)?
        .into_iter()
        .map(|text| (N::FirstHalfAboveMonth, text));
    let weeks = salary_weeks_not_stated(&env, &employees, last)?
        .into_iter()
        .map(|text| (N::SalaryWeekNotStated, text));
    let mut out: Vec<Notice> = above
        .chain(weeks)
        .map(|(code, text)| Notice::on(code, FieldError::new(field, text)))
        .collect();
    out.extend(revenue_kept(ctx, doc, last, field)?);

    if let Some(employee) = doc.header.read(DismissalHeader::F.employee)? {
        let depth = env.policy(p)?.retro_months()?;
        let docs =
            PayrollDocs::load_from(ctx, &doc.org, p.add_months(-depth), Some(AnyDocRef(doc.id)))?;
        let late = Late::load(&env, p, &docs)?;
        out.extend(past_work::notices(
            &env,
            (&late, &docs),
            (doc, p),
            Some(employee.id()),
            field,
        )?);
    }
    Ok(out)
}

/// The warning of [`posted_days`] at `field` of the dismissal `doc`; none when it has not accrued the
/// pay of its month.
pub(crate) fn revenue_kept(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    last: NaiveDate,
    field: &str,
) -> Result<Option<Notice>> {
    let header = DismissalHeader::F;
    let (Some(employee), Some(_)) = (
        doc.header.read(header.employee)?,
        doc.header.read(header.month_pay)?,
    ) else {
        return Ok(None);
    };
    let env = Env::load(ctx, doc.org)?;
    posted_days::notice(&env, &Employee::load(ctx, &employee.id())?, last, field)
}

/// Why the stored pay of the month of the dismissal `doc` cannot be posted: other documents were
/// posted after it was calculated.
pub(crate) fn final_month_error(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    employee: Id,
    last: NaiveDate,
) -> Result<Option<String>> {
    const AGAIN: &str = "Перерахуйте документ і запишіть його";
    let p = Period::of(last);
    let env = Env::load(ctx, doc.org)?;
    let rows = accrual_rows(doc, p)?;

    let salary = |r: &&AccrualRow| {
        env.kinds
            .get(&r.kind)
            .is_some_and(|k| k.method == Method::Salary)
    };
    let docs = PayrollDocs::load_from(ctx, &doc.org, p, Some(AnyDocRef(doc.id)))?;
    let mut accrued = if rows.iter().any(|r| salary(&r)) {
        salary_in(&env, &docs, p, employee, Some(last))?
    } else {
        None
    };
    let mut others = of_month(&docs.by_period, p);
    others.extend(of_month(&docs.dismissals, p));
    for r in &rows {
        if accrued.is_none() {
            accrued = accrued_from(&env, &others, p, r)?;
        }
    }
    if let Some(title) = accrued {
        return Ok(Some(format!(
            "Зарплату за {} працівникові вже нараховано документом «{title}». {AGAIN}",
            p.label_ua()
        )));
    }

    let advances: Vec<interim::InterimDoc> = interim::load_month(ctx, &doc.org, p)?
        .into_iter()
        .filter(|d| d.doc_type == ADVANCE_DOC)
        .collect();
    let emp = Employee::load(ctx, &employee)?;
    let tl = Timeline::load(ctx, &doc.org, &emp)?;
    let offset: Amount = advance_offsets(&env, (&emp, &tl), p, &advances, false)?
        .iter()
        .map(|(r, _)| r.amount)
        .sum();
    let stored: Amount = rows
        .iter()
        .filter(|r| {
            env.kinds
                .get(&r.kind)
                .is_some_and(|k| k.method == Method::AdvanceOffset)
        })
        .map(|r| r.amount)
        .sum();
    Ok((offset != stored).then(|| {
        format!(
            "Нараховане за першу половину місяця змінилося після розрахунку звільнення. {AGAIN}"
        )
    }))
}
