//! The pay by the measures of other documents ([`super::measured`]) for the months before the
//! payroll's.
//!
//! The rate is on the card of the employee, not in the document, so a rate set back to an accrued
//! month gives a pay for documents the payroll of that month had seen. The accountant may have paid
//! them by a row of his own, and nothing in the books shows it. So the next payroll accrues only the
//! documents first posted after the payroll of their month ([`PastWork::rows`]) and names the rest
//! ([`notices`]). A later edit or repost of either document changes nothing.
//!
//! A day of a shop whose sellers are not known without a timesheet is left out of the late documents
//! too: the payroll of the month does not stop for the timesheet of an earlier one.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use super::{measured, shop_days};
use crate::domain::text::fmt_amount;
use crate::payroll::calc::late::{Late, note_late};
use crate::payroll::calc::salary::RowTraces;
use crate::payroll::calc::{AccrualRow, Env, PayrollDocs, accrual_rows};
use crate::payroll::rules::notices::PayrollDocNotice as N;

/// The unpaid rows of the past months, by what becomes of them.
#[derive(Default)]
pub(super) struct PastWork {
    /// Of the documents first posted after the payroll of their month: accrued.
    pub rows: Vec<(AccrualRow, RowTraces)>,
    /// Of the documents the payroll of their month had seen, and of those whose first posting is
    /// not known: a warning costs less than a second payment.
    seen: Vec<AccrualRow>,
    without_timesheet: Vec<AccrualRow>,
}

impl PastWork {
    pub fn read_t(
        env: &Env<'_>,
        (late, docs): (&Late, &PayrollDocs),
        on: bool,
    ) -> Result<PastWork> {
        let mut out = PastWork::default();
        for &month in late.months() {
            let rows = unpaid_t(env, late, month, on)?;
            if rows.is_empty() {
                continue;
            }

            let accrued_at = last_first_posted(env, docs.by_period.get(&month))?;
            let mut entered_later = Vec::new();
            for (row, traces) in rows {
                if is_posted_after(env, row.source.as_ref(), accrued_at.as_deref())? {
                    entered_later.push((row, traces));
                } else {
                    out.seen.push(row);
                }
            }

            let rows: Vec<AccrualRow> = entered_later.iter().map(|(row, _)| row.clone()).collect();
            let unknown = shop_days::unknown_shifts(env, &rows)?;
            for (mut row, traces) in entered_later {
                if unknown.iter().any(|shift| shift.pays(&row)) {
                    out.without_timesheet.push(row);
                } else {
                    note_late(&mut row);
                    out.rows.push((row, traces));
                }
            }
        }
        Ok(out)
    }
}

/// The rows by the measures of `month` that no posted payroll has paid. The kind of a row is not
/// compared: a salary set later turns the piece-rate pay into the percent of the revenue.
pub(super) fn unpaid_t(
    env: &Env<'_>,
    late: &Late,
    month: Period,
    on: bool,
) -> Result<Vec<(AccrualRow, RowTraces)>> {
    let mut rows = measured::rows_t(env, (month, month.last_day()), on)?;
    rows.retain(|(row, _)| !late.has_document(row));
    Ok(rows)
}

/// The latest of the first postings of the `payrolls` of a month; `None` when one of them is not
/// known.
fn last_first_posted(env: &Env<'_>, payrolls: Option<&Vec<Id>>) -> Result<Option<String>> {
    let mut last = None;
    for id in payrolls.into_iter().flatten() {
        let Some(at) = env.ctx.document_first_posted_at(id)? else {
            return Ok(None);
        };
        last = last.max(Some(at));
    }
    Ok(last)
}

/// Whether the document `source` was first posted after the moment `accrued_at`; `false` when either
/// is not known.
fn is_posted_after(env: &Env<'_>, source: Option<&Id>, accrued_at: Option<&str>) -> Result<bool> {
    let (Some(source), Some(accrued_at)) = (source, accrued_at) else {
        return Ok(false);
    };
    let posted_at = env.ctx.document_first_posted_at(source)?;
    Ok(posted_at.is_some_and(|at| at.as_str() > accrued_at))
}

/// What the document `doc` of month `p` with its accruals leaves out of the pay for the past
/// months, at `field`; for a dismissal, of its `employee` alone.
pub(crate) fn notices(
    env: &Env<'_>,
    (late, docs): (&Late, &PayrollDocs),
    (doc, p): (&Document, Period),
    employee: Option<Id>,
    field: &str,
) -> Result<Vec<Notice>> {
    let past = PastWork::read_t(env, (late, docs), false)?;
    let entered = accrual_rows(doc, p)?;
    let is_told = |row: &AccrualRow| {
        employee.is_none_or(|e| e == row.employee)
            && !entered
                .iter()
                .any(|e| e.employee == row.employee && e.source == row.source)
    };
    let seen = past.seen.into_iter().filter(is_told).collect();
    let mut texts = seen_texts(env, seen)?;

    let unknown_days: Vec<AccrualRow> =
        past.without_timesheet.into_iter().filter(is_told).collect();
    for month in late.months() {
        let rows: Vec<AccrualRow> = unknown_days
            .iter()
            .filter(|row| row.action == *month)
            .cloned()
            .collect();
        let shifts = shop_days::unknown_shifts(env, &rows)?;
        texts.extend(shop_days::left_out_advised(
            env,
            &shifts,
            &rows,
            "Проведіть табель і заповніть документ знову",
        )?);
    }
    Ok(texts
        .into_iter()
        .map(|text| Notice::on(N::PastPieceWorkNotAccrued, FieldError::new(field, text)))
        .collect())
}

/// One text for each employee: the months, the sum and the two ways out.
fn seen_texts(env: &Env<'_>, rows: Vec<AccrualRow>) -> Result<Vec<String>> {
    let mut by_employee: BTreeMap<Id, (BTreeSet<Period>, Amount)> = BTreeMap::new();
    for row in rows {
        let (months, sum) = by_employee.entry(row.employee).or_default();
        months.insert(row.action);
        *sum += row.amount;
    }

    let mut out = Vec::new();
    for (employee, (months, sum)) in by_employee {
        let months: Vec<String> = months.into_iter().map(Period::label_ua).collect();
        out.push(format!(
            "{}: за {} не нараховано {} грн за розцінкою з картки. Подорожні листи чи Z-звіти проведено до зарплати свого місяця, тож цю роботу могли вже оплатити. Якщо не оплачено, додайте рядок нарахування вручну з місяцем дії, за який доплачуєте. Якщо оплачено, поставте в розцінці «Діє з» перше число місяця, за який зарплати ще немає",
            env.ctx.catalog_item(&employee)?.name,
            months.join(", "),
            fmt_amount(sum),
        ));
    }
    out.sort();
    Ok(out)
}
