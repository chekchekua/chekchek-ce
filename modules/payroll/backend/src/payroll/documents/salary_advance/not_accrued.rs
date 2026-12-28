//! The employees who worked in the first half of the month and have no row in its document: the
//! salary of a piece worker comes from the posted orders, waybills and reports of the shop, so
//! «Заповнити» has nothing for one whose papers are not posted yet. Wages are paid at least twice a
//! month (ст. 115 КЗпП).

use std::collections::BTreeSet;

use module_sdk_ledger::catalog::uk_sort_key;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::piece_rows::PieceRows;
use super::{AdvanceAccrualLine, first_half_end};
use crate::hr::{Employee, Timeline};
use crate::payroll::calc::salary::salary_in_range;
use crate::payroll::calc::{Env, PayrollDocs, T_ACCRUALS, final_month};
use crate::payroll::model::catalogs::accrual_kind::kind_codes;
use crate::payroll::rules::notices::PayrollDocNotice as N;

/// One warning that names them. A document without rows is not filled yet.
pub(super) fn notice(
    env: &Env<'_>,
    doc: &Document,
    p: Period,
    (docs, piece): (&PayrollDocs, &PieceRows),
) -> Result<Option<Notice>> {
    let mut paid: BTreeSet<Id> = BTreeSet::new();
    for row in doc.rows(T_ACCRUALS) {
        if let Some(e) = row.read(AdvanceAccrualLine::F.employee)? {
            paid.insert(e.id());
        }
    }
    if paid.is_empty() {
        return Ok(None);
    }

    // A dismissal pays the days of its month itself.
    for row in final_month::dismissal_rows(env, docs, p)? {
        paid.insert(row.employee);
    }
    // The percent that waits for a timesheet has a warning of its own.
    paid.extend(piece.waiting());

    let mut names = Vec::new();
    for emp in env.employees() {
        if !paid.contains(&emp.id) && worked_without_salary(env, emp, p)? {
            names.push(emp.name.as_str());
        }
    }
    if names.is_empty() {
        return Ok(None);
    }
    names.sort_by_cached_key(|name| uk_sort_key(name));

    Ok(Some(Notice::on(
        N::FirstHalfNotAccrued,
        FieldError::new(
            T_ACCRUALS,
            format!(
                "За 1–15 число нічого не нараховано: {}. Вони працювали, окладу не мають, а проведених нарядів, подорожніх листів чи Z-звітів за ці дні немає. Зарплату виплачують не рідше двох разів на місяць (ст. 115 КЗпП): проведіть їх і повторіть «Заповнити» або додайте рядок",
                names.join(", ")
            ),
        ),
    )))
}

/// Whether the employee worked in the first half of `p` on terms without a salary.
fn worked_without_salary(env: &Env<'_>, emp: &Employee, p: Period) -> Result<bool> {
    if emp.employment.is_contractor() {
        return Ok(false);
    }
    let range = (p.first_day(), first_half_end(p));
    let tl = Timeline::load(env.ctx, &env.org, emp)?;
    if !tl.employed_any(range.0, range.1) {
        return Ok(false);
    }
    let kind = env.kinds.by_code(kind_codes::SALARY)?.id;
    let calc = salary_in_range(env, kind, emp, &tl, p, range, None, false)?;
    Ok(calc.rows.is_empty() && calc.unpaid.iter().any(|part| part.days > 0))
}
