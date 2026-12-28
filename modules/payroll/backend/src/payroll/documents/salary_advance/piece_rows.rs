//! The piece-rate pay of the first half of a month and what of it waits for a timesheet.
//!
//! The percent of the revenue of a day belongs to those who worked on it. The monthly payroll
//! refuses a day whose sellers are not known ([`shop_days::check`]). The accrual for the first half
//! leaves the percent of such a day out and says to whom and why: ч. 3 ст. 115 КЗпП asks it for not
//! less than the pay by the tariff or the salary for the time worked, and the monthly payroll
//! accrues the percent in full.

use std::collections::BTreeSet;

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::payroll::calc::salary::RowTraces;
use crate::payroll::calc::{
    AccrualRow, Env, PayrollDocs, T_ACCRUALS, accrual_rows, doc_period, final_month,
};
use crate::payroll::documents::piece_work::shop_days::{self, UnknownShift};
use crate::payroll::documents::piece_work::{first_half_rows_t, measured};
use crate::payroll::rules::notices::PayrollDocNotice as N;

/// The piece-rate rows of the first half that no dismissal has accrued.
pub(super) struct PieceRows {
    pub rows: Vec<(AccrualRow, RowTraces)>,
    /// The rows of the days of `unknown`: not accrued.
    left_out: Vec<AccrualRow>,
    unknown: Vec<UnknownShift>,
}

impl PieceRows {
    pub fn read_t(env: &Env<'_>, docs: &PayrollDocs, p: Period, on: bool) -> Result<Self> {
        let mut found = Vec::new();
        for (row, traces) in first_half_rows_t(env, p, on)? {
            if !final_month::dismissal_accrued(env, docs, p, &row)? {
                found.push((row, traces));
            }
        }
        let rows: Vec<AccrualRow> = found.iter().map(|(row, _)| row.clone()).collect();
        let unknown = shop_days::unknown_shifts(env, &rows)?;

        let (left_out, rows): (Vec<_>, Vec<_>) = found
            .into_iter()
            .partition(|(row, _)| unknown.iter().any(|shift| shift.pays(row)));
        Ok(PieceRows {
            rows,
            left_out: left_out.into_iter().map(|(row, _)| row).collect(),
            unknown,
        })
    }

    /// The employees whose percent waits for a timesheet.
    pub fn waiting(&self) -> impl Iterator<Item = Id> + '_ {
        self.left_out.iter().map(|row| row.employee)
    }
}

/// The error for a first half with nothing to accrue but a percent that waits for a timesheet.
pub(crate) fn check_not_only_unknown(env: &Env<'_>, p: Period) -> Result<()> {
    let docs = PayrollDocs::load_from(env.ctx, &env.org, p, None)?;
    match PieceRows::read_t(env, &docs, p, false)?.unknown.first() {
        Some(shift) => Err(Error::business(shift.refusal(env)?)),
        None => Ok(()),
    }
}

/// Whose percent of the revenue the document leaves out. A document without rows is not filled yet.
pub(super) fn waiting_notices(
    env: &Env<'_>,
    doc: &Document,
    p: Period,
    piece: &PieceRows,
) -> Result<Vec<Notice>> {
    if doc.rows(T_ACCRUALS).is_empty() {
        return Ok(Vec::new());
    }
    let entered = accrual_rows(doc, p)?;

    let mut out = Vec::new();
    let missing: Vec<AccrualRow> = piece
        .left_out
        .iter()
        .filter(|row| !entered.iter().any(|e| is_same_pay(e, row)))
        .cloned()
        .collect();
    for text in shop_days::left_out_texts(env, &piece.unknown, &missing)? {
        out.push(Notice::on(
            N::FirstHalfWithoutRevenue,
            FieldError::new(T_ACCRUALS, text),
        ));
    }
    Ok(out)
}

/// Whose percent of the revenue the document leaves out, and whose is counted without a timesheet.
pub(super) fn notices(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Notice>> {
    let Some(p) = doc_period(doc)? else {
        return Ok(Vec::new());
    };
    let mut numbered = Vec::new();
    for (i, row) in doc.rows(T_ACCRUALS).iter().enumerate() {
        if let Some(row) = AccrualRow::from_row(row, p)? {
            numbered.push((i, row));
        }
    }
    // Without a revenue in the months of the rows there is no percent of it to name, and the staff
    // is not read.
    let mut months: BTreeSet<Period> = numbered.iter().map(|(_, row)| row.action).collect();
    months.insert(p);
    let mut has_works = false;
    for month in months {
        has_works = has_works || measured::has_works(ctx, &doc.org, month)?;
    }
    if !has_works {
        return Ok(Vec::new());
    }

    let env = Env::load(ctx, doc.org)?;
    let docs = PayrollDocs::load_from(ctx, &doc.org, p, None)?;
    let piece = PieceRows::read_t(&env, &docs, p, false)?;
    let mut out = waiting_notices(&env, doc, p, &piece)?;
    for (i, text) in shop_days::without_timesheet(&env, &numbered)? {
        out.push(Notice::on(
            N::RevenueWithoutTimesheet,
            FieldError::new(format!("{T_ACCRUALS}[{i}].amount"), text),
        ));
    }
    Ok(out)
}

/// Whether both rows pay one employee by one document.
fn is_same_pay(a: &AccrualRow, b: &AccrualRow) -> bool {
    a.employee == b.employee && a.source == b.source
}
