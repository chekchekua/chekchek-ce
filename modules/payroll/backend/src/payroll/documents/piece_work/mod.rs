//! Piece-rate pay: document `payroll.piece_work_order` («Наряд на відрядну роботу»).
//!
//! * КЗпП ст. 97 ч. 1: labour is paid by the time, by the piece or by other systems; ч. 2: the
//!   enterprise itself sets the rates in the collective agreement. So the document takes the rate
//!   as entered.
//! * Earnings of a row = the accepted quantity × the rate, to the kopeck; the earnings of the order
//!   are their sum. One worker gets it whole. A brigade shares it by the coefficient of labour
//!   participation × the hours (by the coefficient alone when the order has no hours); the leftover
//!   kopecks go to the largest remainders, so the parts add up to the order.
//! * The monthly payroll of the month of the order accrues the part of each worker as a row of the
//!   kind «Відрядна оплата» ([`month_rows_t`]), and the accrual for the first half of the month the
//!   orders of the 1st–15th ([`first_half_rows_t`]). The expense account is that of the worker on
//!   the date of the order. The posted order itself moves nothing.
//! * The same rows of the payroll come from the documents that measure the work themselves, the
//!   waybills and the Z-reports, at the rates of the employee's card ([`measured`]).
//! * The minimum wage is guaranteed to a piece worker too (ст. 3¹ Закону № 108/95): his first row
//!   of the month carries the days worked ([`carry_time`]), and the top-up compares by them.

pub(crate) mod late_topup;
pub(crate) mod measured;
pub mod model;
pub mod participation;
pub(crate) mod past_work;
pub(crate) mod posted_days;
pub(crate) mod shop_days;
pub(crate) mod trip;
pub(crate) mod unstated_trips;
pub mod print {
    pub mod piece_work_form;
}

use std::collections::BTreeSet;

use chrono::NaiveDate;
use module_sdk_ledger::kernel::{Exact, Hours};
use module_sdk_ledger::kinds;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::{DocDraft, DocInvariants, FieldSet, Kind, TypedRow};

use crate::domain::text::{fmt_amount, fmt_date};
use crate::hr::{Employee, Timeline, WorkRate};
use crate::payroll::calc::late::Late;
use crate::payroll::calc::salary::{RowTraces, SalaryCalc, calc_of, doc_source};
use crate::payroll::calc::{AccrualRow, Env, PayrollDocs};
use crate::payroll::documents::salary_advance::first_half_end;
use crate::payroll::explain::salary as rule;
use crate::payroll::model::catalogs::accrual_kind::{Method, kind_codes};

pub use model::{
    PieceWorkHeader, PieceWorkTables, PieceWorkTotals, WORKERS, WORKS, WorkLine, WorkerLine,
};
use participation::Participation;

module_sdk_ledger::document_kind!(
    /// «Наряд на відрядну роботу».
    pub PieceWorkOrder = "payroll.piece_work_order"
);

pub const PIECE_WORK_ORDER: &str = PieceWorkOrder::CODE;

/// The parts of the earnings `total` of an order by `weights`: they add up to it. A brigade whose
/// weights are all zero has nothing to be divided by: everyone gets nothing (the checks of the
/// document name the rows).
fn shares(total: Amount, weights: &[Exact]) -> Result<Vec<Amount>> {
    if weights.iter().sum::<Exact>().is_zero() {
        return Ok(vec![Amount::ZERO; weights.len()]);
    }
    let weights: Vec<_> = weights.iter().map(|w| w.decimal()).collect();
    Ok(Amount::allocate(total, &weights)?)
}

/// The weight of a worker: the participation × the hours, the participation alone when no worker
/// of the order has hours.
fn weight(r: &Row, by_hours: bool) -> Result<Exact> {
    let f = WorkerLine::F;
    // A blank coefficient is the ordinary participation, as the form proposes.
    let part = r
        .read(f.participation)?
        .unwrap_or_else(Participation::ordinary);
    let weight = if !by_hours {
        part.exact()
    } else if let Some(hours) = r.read(f.hours)? {
        part.exact() * Exact::new(hours.value())
    } else {
        // The check of the order asks for the hours of everyone: no part until they are entered.
        Exact::ZERO
    };
    Ok(weight.max_of(Exact::ZERO))
}

/// Computes the earnings of the rows, of the order and of every worker.
fn recompute(doc: &mut Document) -> Result<()> {
    let w = WorkLine::F;
    let mut total = Amount::ZERO;
    for r in doc.rows_mut(WORKS.name()).iter_mut() {
        let amount = match (r.read(w.qty)?, r.read(w.piece_rate)?) {
            (Some(qty), Some(rate)) => qty * rate,
            _ => Amount::ZERO,
        };
        r.write(w.amount, amount);
        total += amount;
    }
    let f = WorkerLine::F;
    let mut by_hours = false;
    for r in doc.rows(WORKERS.name()) {
        by_hours |= r.read(f.hours)?.is_some();
    }
    let weights = doc
        .rows(WORKERS.name())
        .iter()
        .map(|r| weight(r, by_hours))
        .collect::<Result<Vec<_>>>()?;
    let parts = shares(total, &weights)?;
    for (r, part) in doc.rows_mut(WORKERS.name()).iter_mut().zip(parts) {
        r.write(f.amount, part);
    }
    PieceWorkTotals { total }.write(&mut doc.totals);
    Ok(())
}

/// The accrual rows of the posted orders dated in `from..=to`, a row per worker of an order, with
/// the trace of the amount when `on`.
fn rows_t(
    env: &Env<'_>,
    (from, to): (NaiveDate, NaiveDate),
    on: bool,
) -> Result<Vec<(AccrualRow, RowTraces)>> {
    // One read of the period, not a read by each employee.
    let docs = env
        .ctx
        .documents_of_period(&env.org, PIECE_WORK_ORDER, from, to)?;
    if docs.is_empty() {
        return Ok(Vec::new());
    }
    let staff: BTreeSet<Id> = env.employees().map(|e| e.id).collect();

    let kind = env.kinds.by_code(kind_codes::PIECE_WORK)?;
    let mut out = Vec::new();
    for d in &docs {
        let workers = d.table_draft(WORKERS).strict()?;
        if !names_one_of(&workers, &staff) {
            continue;
        }
        for r in workers {
            let (Some(employee), Some(amount)) = (r.employee, r.amount) else {
                continue;
            };
            let mut c = calc_of(on);
            let part = c.amount("orderPart", amount, || doc_source(env.ctx, &d.id));
            let mut row = AccrualRow::new(
                employee,
                kind.reference(),
                Period::of(d.date),
                part.amount(),
            );
            // The place of the expense is that of the day of the order.
            (row.from, row.to) = (Some(d.date), Some(d.date));
            row.source = Some(d.id);
            row.note = note(d, amount)?;
            let traces = c
                .finish(rule::PIECE_WORK, &part)
                .into_iter()
                .map(|t| ("amount", t))
                .collect();
            out.push((row, traces));
        }
    }
    Ok(out)
}

/// Whether one of the `workers` of an order is of the `staff`.
fn names_one_of(workers: &[<WorkerLine as FieldSet>::Draft], staff: &BTreeSet<Id>) -> bool {
    workers
        .iter()
        .any(|r| r.employee.is_some_and(|e| staff.contains(&e.id())))
}

/// The start of the note of a piece-rate row; the order and the calculation follow it.
pub(crate) const ORDER_NOTE: &str = "Відрядна оплата ";

/// How the part of a worker was made: the works of the order and, in a brigade, its earnings.
fn note(d: &Document, part: Amount) -> Result<String> {
    let works = d.table_draft(WORKS).strict()?;
    let text = match works.as_slice() {
        [one] => match (one.qty, one.piece_rate) {
            (Some(qty), Some(rate)) => format!(
                "{} × {}",
                qty.decimal().normalize().to_string().replace('.', ","),
                format::decimal(rate.decimal(), 2, 4)
            ),
            _ => String::new(),
        },
        many => format!("робіт: {}", many.len()),
    };
    let total = works.iter().filter_map(|w| w.amount).sum::<Amount>();
    let whole = if total == part {
        String::new()
    } else {
        format!(
            "; частка в заробітку бригади {} за КТУ й годинами",
            fmt_amount(total)
        )
    };
    Ok(format!(
        "{ORDER_NOTE}за нарядом № {} від {}: {text}{whole}",
        d.number,
        fmt_date(d.date)
    ))
}

/// The rows of the monthly payroll of `p` for every worker of the orders of the month, and those by
/// the measured work ([`measured`]); with those of the past months their payroll did not pay: an
/// order has its own rates, the measured work takes the card's ([`past_work`]).
pub(crate) fn month_rows_t(
    env: &Env<'_>,
    (late, docs): (&Late, &PayrollDocs),
    p: Period,
    on: bool,
) -> Result<Vec<(AccrualRow, RowTraces)>> {
    let mut out = late.rows(env, p, |a| rows_t(env, (a.first_day(), a.last_day()), on))?;
    out.extend(past_work::unpaid_t(env, late, p, on)?);
    out.extend(past_work::PastWork::read_t(env, (late, docs), on)?.rows);
    Ok(out)
}

/// The rows of the accrual for the first half of `p`: the work of the 1st–15th (ч. 3 ст. 115
/// КЗпП: not less than the pay for the time actually worked, which for a piece worker is the
/// product made).
pub(crate) fn first_half_rows_t(
    env: &Env<'_>,
    p: Period,
    on: bool,
) -> Result<Vec<(AccrualRow, RowTraces)>> {
    let mut out = rows_t(env, (p.first_day(), first_half_end(p)), on)?;
    out.extend(measured::rows_t(env, (p, first_half_end(p)), on)?);
    Ok(out)
}

/// Puts the working time of month `p` on the first piece-rate row of an employee without a salary:
/// ст. 3¹ Закону № 108/95 guarantees the minimum wage for the month's norm of labour to a piece
/// worker too, and the time comes from no other row. The rate is the average of the parts of the
/// month. An employee with a salary has the time in the rows of the salary. The days that the row
/// of another posted document carries (`paid`: a dismissal that pays its month) are not repeated.
pub(crate) fn carry_time(
    kind: Id,
    salary: &SalaryCalc,
    p: Period,
    paid: &[&AccrualRow],
    rows: &mut [(AccrualRow, RowTraces)],
) {
    if !salary.rows.is_empty() || salary.norm == 0 {
        return;
    }
    let worked: u32 = salary.unpaid.iter().map(|u| u.days).sum();
    let days = i64::from(worked) - paid.iter().map(|r| r.days).sum::<i64>();
    if days <= 0 {
        return;
    }

    let share: Exact = salary
        .unpaid
        .iter()
        .map(|u| Exact::new(u.days.into()) * Exact::new(u.rate.value()))
        .sum();
    let paid_share: Exact = paid
        .iter()
        // The time of a row is its days with their rate: a row without a rate carries no time.
        .filter_map(|r| Some(Exact::new(r.days.into()) * Exact::new(r.work_rate?.value())))
        .sum();
    let share = share - paid_share;
    if let Some((row, traces)) = rows
        .iter_mut()
        .find(|(r, _)| r.kind == kind && r.action == p)
    {
        row.days = days;
        row.norm_days = Some(salary.norm);
        row.work_rate = share
            .checked_div(Exact::new(days.into()))
            .map(|r| WorkRate::new(r.decimal()));
        // The sum of several parts of the month has no trace of its own: only a whole month has.
        if let [whole] = salary.unpaid.as_slice()
            && paid.is_empty()
        {
            traces.extend(whole.traces.iter().cloned());
        }
    }
}

/// Whether the rows of a kind of `method` carry the working time of the month ([`carry_time`]).
pub(crate) fn carries_time(method: Method) -> bool {
    matches!(method, Method::Salary | Method::PieceWork)
}

/// «Наряд на відрядну роботу».
pub struct PieceWorkOrderType;

impl DocumentType for PieceWorkOrderType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            PIECE_WORK_ORDER,
            "Наряд на відрядну роботу",
            "Наряди на відрядну роботу",
        )
        .keywords(&[
            "відрядна оплата",
            "відрядна робота",
            "розцінка",
            "виробіток",
            "бригадний наряд",
            "КТУ",
            "коефіцієнт трудової участі",
        ])
        .number_prefix("НВР-")
        .total_labels(&[("total", "Усього")])
        .printable()
        .header_of::<PieceWorkHeader>()
        .tables_of::<PieceWorkTables>()
    }

    fn fill(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        recompute(doc)
    }

    fn post(&self, _ctx: &PostingCtx<'_>, _doc: &Document) -> Result<MovementSet> {
        // The earnings are accrued by the payroll of the month of the order.
        Ok(MovementSet::new())
    }
}

/// Invariants of the order (`module_sdk_ledger::typed::DocInvariants`): at least one work and one
/// worker; quantities and rates above zero; employees of the organization under a labour contract
/// on the date, each once; in a brigade the coefficients above zero and the hours of everyone or
/// of nobody; the parts of the workers add up to the earnings of the order.
impl DocInvariants for PieceWorkOrder {
    type Reading = DocDraft<PieceWorkOrder>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        check_works(&doc.tables.piece_works, errors);
        check_workers(doc, ctx, errors)?;
        if !errors.is_empty() {
            return Ok(());
        }
        let total: Amount = doc.tables.piece_works.iter().filter_map(|w| w.amount).sum();
        let parts: Amount = doc.tables.workers.iter().filter_map(|w| w.amount).sum();
        if total != parts {
            errors.push(FieldError::new(
                WORKERS.name(),
                format!(
                    "Суми виконавців ({}) не дорівнюють заробітку за нарядом ({}): запишіть документ ще раз",
                    fmt_amount(parts),
                    fmt_amount(total)
                ),
            ));
        }
        Ok(())
    }
}

type WorkDraft = <WorkLine as FieldSet>::Draft;

fn check_works(works: &[WorkDraft], errors: &mut Vec<FieldError>) {
    let f = WorkLine::F;
    if works.is_empty() {
        errors.push(FieldError::new(WORKS.name(), "Додайте хоча б одну роботу"));
    }
    for (i, w) in works.iter().enumerate() {
        if !w.qty.is_some_and(|q| q.is_positive()) {
            errors.push(WORKS.row_error(i, f.qty, "прийнята кількість має бути більшою за нуль"));
        }
        if !w.piece_rate.is_some_and(|p| p.is_positive()) {
            errors.push(WORKS.row_error(i, f.piece_rate, "розцінка має бути більшою за нуль"));
        }
    }
}

fn check_workers(
    doc: &DocDraft<PieceWorkOrder>,
    ctx: &dyn module_sdk_ledger::PostingReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = WorkerLine::F;
    let workers = &doc.tables.workers;
    if workers.is_empty() {
        errors.push(FieldError::new(
            WORKERS.name(),
            "Додайте хоча б одного виконавця",
        ));
    }

    let by_hours = workers.iter().any(|w| w.hours.is_some());
    let mut seen = BTreeSet::new();
    for (i, w) in workers.iter().enumerate() {
        if w.participation.is_some_and(|k| !k.is_positive()) {
            errors.push(WORKERS.row_error(i, f.participation, "КТУ має бути більшим за нуль"));
        }
        if by_hours && !w.hours.is_some_and(Hours::is_positive) {
            errors.push(WORKERS.row_error(
                i,
                f.hours,
                "заповніть години всіх виконавців або не заповнюйте нікому",
            ));
        }

        let Some(e) = w.employee else {
            continue;
        };
        let item = ctx.catalog_item_of(kinds::Employee::CODE, &e.id())?;
        if item.org != Some(doc.doc.org) {
            errors.push(WORKERS.row_error(
                i,
                f.employee,
                format!("працівник «{}» належить іншій організації", item.name),
            ));
            continue;
        }
        if !seen.insert(e.id()) {
            errors.push(WORKERS.row_error(
                i,
                f.employee,
                format!("«{}» уже є серед виконавців наряду", item.name),
            ));
        }

        let emp = Employee::from_item(&item)?;
        let tl = Timeline::load(ctx, &doc.doc.org, &emp)?;
        if emp.employment.is_contractor() || !tl.is_employed_on(doc.doc.date) {
            errors.push(WORKERS.row_error(
                i,
                f.employee,
                format!(
                    "«{}» не працює за трудовим договором на {}; роботу за цивільно-правовим договором оформлює акт",
                    item.name,
                    fmt_date(doc.doc.date)
                ),
            ));
        }
    }
    Ok(())
}

/// Registers the document type and its print form.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.document(PieceWorkOrderType)
        .place("payroll", 15)
        .print(print::piece_work_form::PieceWorkForm)
        .typed::<PieceWorkOrder>()
        .invariants();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;

    #[test]
    fn the_parts_of_a_brigade_add_up_to_the_order() {
        // 100,00 shared equally by three: 33,34 + 33,33 + 33,33
        let parts = shares(Amount::from_int(100), &[Exact::new(dec!(1)); 3]).unwrap();
        assert_eq!(parts.iter().copied().sum::<Amount>(), Amount::from_int(100));
        assert_eq!(parts[1], parts[2]);
        assert_eq!(
            shares(Amount::from_int(100), &[Exact::ZERO]).unwrap(),
            [Amount::ZERO]
        );
    }
}
