//! A bonus of a person who gets no wages. A bonus order plans an accrual of the monthly payroll,
//! and the payroll has no performers of a civil-law or a gig contract: their fee is accrued by the
//! act of the work. The incentives of ст. 143 КЗпП are for employees; the labour law does not cover
//! a gig contract at all (ч. 4 ст. 3 КЗпП), and the contract itself raises the gig fee (ч. 2 ст. 19
//! Закону № 1667-IX). So such a bonus would reach neither the payroll nor the act.

use std::collections::BTreeSet;

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::{IncentiveLine, IncentiveTables, T_ROWS, is_bonus};
use crate::hr::model::catalogs::employee::{Employee, EmploymentType};

/// Why a bonus of `emp` is not accrued and what to do instead; `None`: an employee.
pub(super) fn no_bonus(emp: &Employee) -> Option<String> {
    match emp.employment {
        EmploymentType::Main | EmploymentType::InternalCombo | EmploymentType::ExternalCombo => {
            None
        }
        EmploymentType::Gph => Some(format!(
            "«{}» працює за договором ЦПХ: премію за наказом нараховує «Нарахування зарплати», а виконавця за договором ЦПХ у ньому немає, бо заохочення застосовують до працівників за трудовим договором (ст. 143 КЗпП). Збільшення винагороди погоджують у договорі, а суму вносять окремим рядком у документ «Акт виконаних робіт». Якщо договір трудовий, виправте «Вид зайнятості» в картці працівника",
            emp.name
        )),
        EmploymentType::Gig => Some(format!(
            "«{}» — гіг-спеціаліст: премію за наказом нараховує «Нарахування зарплати», а гіг-спеціаліста в ньому немає, бо законодавство про працю на гіг-контракт не поширюється (ч. 4 ст. 3 КЗпП). Збільшення винагороди передбачають у гіг-контракті (ч. 2 ст. 19 Закону № 1667-IX), а суму вносять окремим рядком у документ «Акт виконаних робіт»",
            emp.name
        )),
    }
}

/// The bonus rows of `doc` to contractors: the employee of the row and the error at the row.
pub(super) fn bonus_rows(ctx: &dyn BoundedReads, doc: &Document) -> Result<Vec<(Id, FieldError)>> {
    let (rows, f) = (IncentiveTables::F.rows, IncentiveLine::F);
    let mut out = Vec::new();
    for (i, r) in doc.rows(T_ROWS).iter().enumerate() {
        if !is_bonus(r)? {
            continue;
        }
        let Some(id) = r.read(f.employee)?.map(|e| e.id()) else {
            continue;
        };
        if ctx.catalog_item_opt(&id)?.is_none() {
            continue;
        }

        if let Some(text) = no_bonus(&Employee::load(ctx, &id)?) {
            out.push((id, rows.row_error(i, f.employee, text)));
        }
    }
    Ok(out)
}

/// The employees whose bonus the posted version of `doc` already has: it is posted again with a
/// warning, so that a book kept earlier, or before the card got another kind of employment, stands.
pub(super) fn posted_before(ctx: &dyn PostingReads, doc: &Document) -> Result<BTreeSet<Id>> {
    let mut out = BTreeSet::new();
    let Some(stored) = ctx.document_opt(&doc.id)?.filter(Document::is_posted) else {
        return Ok(out);
    };

    for r in stored.rows(T_ROWS) {
        if is_bonus(r)?
            && let Some(e) = r.read(IncentiveLine::F.employee)?
        {
            out.insert(e.id());
        }
    }
    Ok(out)
}
