//! The rows accrued for a period of several months, split by the months.

use module_sdk_ledger::kernel::format_date_ua;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::{Env, T_ACCRUALS};
use crate::domain::text::fmt_amount;
use crate::payroll::documents::gph_act::month_parts;
use crate::payroll::documents::payroll_accrual::model::AccrualLine;

/// A row of a kind accrued for a period of several months ([`Method::split_by_months`]: the average
/// for a forced absence, the difference for a lower-paid work), entered as one row for its whole
/// period, is split into equal parts for the calendar months of the period, the last one taking the
/// remaining kopecks. The split is by абз. 1, 2 ч. 2 ст. 7 Закону № 2464-VI: the ESV is charged «на
/// суму, що визначається шляхом ділення … на кількість місяців, за які вона нарахована» (by the
/// number of months, as for the civil-law fee). Each part has its month of action. A row within one
/// month keeps its month.
pub(super) fn split_period_rows(env: &Env<'_>, doc: &mut Document) -> Result<()> {
    let f = AccrualLine::F;
    let split = |r: &Row| -> Result<bool> {
        Ok(env
            .kinds
            .of_row(r)?
            .is_some_and(|k| k.method.split_by_months()))
    };

    let mut any = false;
    for r in doc.rows(T_ACCRUALS) {
        if split(r)? {
            any = true;
            break;
        }
    }
    if !any {
        return Ok(());
    }

    let rows = doc.rows(T_ACCRUALS).to_vec();
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let (Some(from), Some(to), Some(amount)) = (
            row.read(f.date_from)?,
            row.read(f.date_to)?,
            row.read(f.amount)?,
        ) else {
            out.push(row);
            continue;
        };
        if !split(&row)? || to < from {
            out.push(row);
            continue;
        }
        let parts = month_parts(amount, from, to);
        if parts.len() < 2 {
            let mut row = row;
            row.write(f.action_period, Period::of(from));
            out.push(row);
            continue;
        }
        let n = parts.len();
        let note = row.read(f.note)?;
        for (month, a, b, part) in parts {
            let mut r = row.clone();
            r.write(f.action_period, month);
            r.write(f.date_from, a);
            r.write(f.date_to, b);
            r.write(f.amount, part);
            let share = format!(
                "частка за {}: {} / {n} міс. ({}–{}; абз. 2 ч. 2 ст. 7 Закону № 2464-VI)",
                month.label_ua(),
                fmt_amount(amount),
                format_date_ua(from),
                format_date_ua(to),
            );
            let text = match &note {
                Some(n) if !n.is_empty() => format!("{n}; {share}"),
                _ => share,
            };
            r.write(f.note, text);
            out.push(r);
        }
    }
    *doc.rows_mut(T_ACCRUALS) = out;
    Ok(())
}
