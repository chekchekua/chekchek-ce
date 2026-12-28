//! A posted dismissal with a percent of the revenue of days nobody knows the sellers of any more.
//!
//! A new dismissal is refused without the timesheet ([`super::shop_days::check`]): the pay is due on
//! its day (ст. 116 КЗпП), so it must be right. A posted one was right when it was posted; the card
//! of another seller has got a rate since, or a Z-report came later. The pay of those days stays as
//! it was posted ([`keep`]), and the document says so ([`notice`]).

use std::collections::BTreeSet;

use chrono::NaiveDate;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use super::{measured, shop_days};
use crate::domain::text::fmt_date;
use crate::hr::Employee;
use crate::payroll::calc::salary::RowTraces;
use crate::payroll::calc::{AccrualRow, Env, accrual_rows};
use crate::payroll::rules::notices::PayrollDocNotice as N;

/// The filled `rows` of month `p` of the dismissal `doc`: refused for a new one when the sellers of
/// a day are not known; in a posted one the rows of such days are those it was posted with.
pub(crate) fn keep(
    env: &Env<'_>,
    doc: &Id,
    p: Period,
    rows: Vec<(AccrualRow, RowTraces)>,
) -> Result<Vec<(AccrualRow, RowTraces)>> {
    let of_month: Vec<AccrualRow> = rows.iter().map(|(row, _)| row.clone()).collect();
    let Some(posted) = env.ctx.document_opt(doc)?.filter(Document::is_posted) else {
        shop_days::check(env, &of_month)?;
        return Ok(rows);
    };
    let unknown = shop_days::unknown_shifts(env, &of_month)?;
    if unknown.is_empty() {
        return Ok(rows);
    }

    let posted = accrual_rows(&posted, p)?;
    let mut out = Vec::new();
    for (row, traces) in rows {
        if !unknown.iter().any(|shift| shift.pays(&row)) {
            out.push((row, traces));
            continue;
        }
        let as_posted = posted
            .iter()
            .find(|r| r.employee == row.employee && r.source == row.source);
        // The explanation of a sum left as it was stays with it.
        out.extend(as_posted.map(|r| (r.clone(), RowTraces::default())));
    }
    Ok(out)
}

/// The warning, at `field`, that the pay of some days up to `last` stays as it was posted.
pub(crate) fn notice(
    env: &Env<'_>,
    employee: &Employee,
    last: NaiveDate,
    field: &str,
) -> Result<Option<Notice>> {
    let p = Period::of(last);
    let rows: Vec<AccrualRow> = measured::rows_t(env, (p, last), false)?
        .into_iter()
        .map(|(row, _)| row)
        .filter(|row| row.employee == employee.id)
        .collect();
    let unknown = shop_days::unknown_shifts(env, &rows)?;
    if unknown.is_empty() {
        return Ok(None);
    }

    let dates: BTreeSet<NaiveDate> = unknown.iter().map(|shift| shift.date()).collect();
    let dates: Vec<String> = dates.into_iter().map(fmt_date).collect();
    let nobody_knows: BTreeSet<&str> = unknown.iter().flat_map(|shift| shift.unknown()).collect();
    let text = format!(
        "{}: відсоток від виручки за {} не перераховано, у звільненні лишилося те, з чим його проведено. Відсоток за ці дні тепер мають кілька працівників або він ділиться між ними, а табеля за {} немає ({}). Проведіть табель і запишіть звільнення знову",
        employee.name,
        dates.join(", "),
        p.label_ua(),
        nobody_knows.into_iter().collect::<Vec<_>>().join(", "),
    );
    Ok(Some(Notice::on(
        N::DismissalRevenueKept,
        FieldError::new(field, text),
    )))
}
