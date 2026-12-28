//! `hr.timeSheet.fill`: the cells of the month from the schedules and the posted documents.

use std::collections::BTreeSet;

use module_sdk_ledger::document::fill;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::cells::{
    CELLS_FILLED, Cell, EnteredRow, Planner, T_CELLS, code_of, derived_row, deviations_only,
    read_rows,
};
use super::{T_ROWS, TimesheetCell, TimesheetHeader};
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::catalogs::time_code;
use crate::hr::queries::employment::Timeline;

/// Fills the cells of the month from schedules and documents. With `keep_manual`, the (employee,
/// day) pairs that have a cell marked `manual` keep their cells.
///
/// The employees are those of the schedule of the month and the division, plus those added to the
/// timesheet by hand (a «Додано вручну» row or «Змінено вручну» cells), whom the fill keeps, with
/// their cells by the schedule, even outside the division (the summary names them with the reason,
/// [`super::staff::fill_summary`]). With `only`, just the listed employees are filled (Ins,
/// «Підбір» of the grid): they get «Додано вручну» rows and the cells by the schedule, and the rest
/// of the timesheet is kept as it is.
pub fn fill(
    ctx: &ReadCtx<'_>,
    doc: &mut Document,
    keep_manual: bool,
    only: Option<&[Id]>,
) -> Result<()> {
    let h = TimesheetHeader::F;
    let period = doc.header.read(h.period)?.ok_or_else(|| {
        Error::field(
            format!("doc.header.{}", h.period.name()),
            format!("Не заповнено поле «{}»", h.period.label()),
        )
    })?;
    let planner = Planner::load(ctx, &doc.org, period)?;

    // What the accountant entered in the document rows.
    let entered = read_rows(doc)?;
    let staff = match only {
        Some(ids) => FilledStaff::listed(ctx, doc, ids)?,
        None => FilledStaff::of_schedule(ctx, doc, &planner, period, &entered, keep_manual)?,
    };

    // Without «Зберегти змінені вручну» the typed cells are replaced too.
    if !keep_manual {
        for r in doc.rows_mut(T_CELLS) {
            r.unset(TimesheetCell::F.manual);
            r.remove(fill::ORIGIN);
        }
    }
    let mut generated: Vec<Cell> = planner.month(period, &staff.planned);
    if deviations_only(doc)? {
        // Only the days that differ from the schedule (absences, documents' hours).
        generated.retain(|c| c.source.is_some());
    }

    // Filling only some employees keeps the cells of the others as they are.
    let others = match only {
        Some(_) => take_cells_of_others(doc, &staff)?,
        None => Vec::new(),
    };
    fill::merge_into(
        doc,
        &CELLS_FILLED,
        generated.iter().map(Cell::generated).collect(),
    )?;
    doc.rows_mut(T_CELLS).extend(others);

    let kept: &[EnteredRow] = if only.is_some() { &entered } else { &[] };
    let order = row_order(doc, kept, &staff)?;
    sort_cells(doc, &order)?;
    let rows = order
        .iter()
        .map(|id| employee_row(*id, &entered, &staff.by_hand))
        .collect();
    doc.tables.insert(T_ROWS.into(), rows);
    Ok(())
}

/// Whom the fill plans, and which employees were added by hand (some may have no plan: no such
/// card, or a civil-law contractor).
struct FilledStaff {
    planned: Vec<(Employee, Timeline)>,
    by_hand: BTreeSet<Id>,
}

impl FilledStaff {
    /// The employees listed by «Підбір».
    fn listed(ctx: &ReadCtx<'_>, doc: &Document, ids: &[Id]) -> Result<Self> {
        let mut planned = Vec::new();
        for id in ids {
            planned.extend(plannable(ctx, doc, id)?);
        }
        Ok(FilledStaff {
            planned,
            by_hand: ids.iter().copied().collect(),
        })
    }

    /// The employees of the schedule of the month and the division, and those added by hand.
    fn of_schedule(
        ctx: &ReadCtx<'_>,
        doc: &Document,
        planner: &Planner<'_>,
        period: Period,
        entered: &[EnteredRow],
        keep_manual: bool,
    ) -> Result<Self> {
        let mut by_hand: BTreeSet<Id> = entered
            .iter()
            .filter(|row| row.manual)
            .map(|row| row.employee)
            .collect();
        if keep_manual {
            for r in doc.rows(T_CELLS) {
                if CELLS_FILLED.is_entered(r)? {
                    by_hand.extend(employee_of(r)?);
                }
            }
        }

        let division = doc.header.read(TimesheetHeader::F.division)?;
        let mut planned = planner.employees(period, division.map(|d| d.id()))?;
        for id in &by_hand {
            if !planned.iter().any(|(e, _)| e.id == *id) {
                planned.extend(plannable(ctx, doc, id)?);
            }
        }
        Ok(FilledStaff { planned, by_hand })
    }
}

/// The employee with the terms, `None` if the fill has no plan for them: no such card, or a
/// civil-law contractor (the summary names the reason, [`super::staff::fill_summary`]). Any other
/// read failure is an error of the fill, not a silent skip.
fn plannable(ctx: &ReadCtx<'_>, doc: &Document, id: &Id) -> Result<Option<(Employee, Timeline)>> {
    let Some(emp) = Employee::load_opt(ctx, id)?.filter(|e| !e.employment.is_contractor()) else {
        return Ok(None);
    };
    let tl = Timeline::load(ctx, &doc.org, &emp)?;
    Ok(Some((emp, tl)))
}

/// The employee of a cell.
fn employee_of(cell: &Row) -> Result<Option<Id>> {
    Ok(cell.read(TimesheetCell::F.employee)?.map(|e| e.id()))
}

/// Takes the cells of the employees that the fill does not plan out of the document.
fn take_cells_of_others(doc: &mut Document, staff: &FilledStaff) -> Result<Vec<Row>> {
    let (mut mine, mut others) = (Vec::new(), Vec::new());
    for r in doc.rows(T_CELLS) {
        let planned =
            employee_of(r)?.is_some_and(|id| staff.planned.iter().any(|(e, _)| e.id == id));
        if planned {
            mine.push(r.clone());
        } else {
            others.push(r.clone());
        }
    }
    doc.tables.insert(T_CELLS.into(), mine);
    Ok(others)
}

/// The employees of the timesheet in the order of its rows: the kept rows, the planned employees,
/// those added by hand who work no day of the month (they keep the row, with no cells), and those
/// whose typed cells the fill kept.
fn row_order(doc: &Document, kept: &[EnteredRow], staff: &FilledStaff) -> Result<Vec<Id>> {
    let mut order: Vec<Id> = kept.iter().map(|row| row.employee).collect();
    let mut with_cells = Vec::new();
    for r in doc.rows(T_CELLS) {
        with_cells.extend(employee_of(r)?);
    }
    let rest = staff
        .planned
        .iter()
        .map(|(e, _)| e.id)
        .chain(staff.by_hand.iter().copied())
        .chain(with_cells);
    for id in rest {
        if !order.contains(&id) {
            order.push(id);
        }
    }
    Ok(order)
}

/// Sorts the cells by the employee in the order of the rows, the day and the digit of the code.
fn sort_cells(doc: &mut Document, order: &[Id]) -> Result<()> {
    let mut keyed = Vec::new();
    for r in doc.rows(T_CELLS) {
        // A cell without an employee has no row and goes last.
        let row = match employee_of(r)? {
            Some(id) => order.iter().position(|x| *x == id),
            None => None,
        };
        // A code with no digit goes after the codes of П-5.
        // saturate: a letter outside the classifier goes after its digital codes
        let digit = time_code::by_letter(&code_of(r)?).map_or("99", |d| d.digit);
        let key = (row.is_none(), row, r.read(TimesheetCell::F.date)?, digit);
        keyed.push((key, r.clone()));
    }
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    *doc.rows_mut(T_CELLS) = keyed.into_iter().map(|(_, r)| r).collect();
    Ok(())
}

/// The row of an employee: derived from the cells, or «Додано вручну» with what the accountant
/// entered in it.
fn employee_row(id: Id, entered: &[EnteredRow], by_hand: &BTreeSet<Id>) -> Row {
    let mut row = match entered.iter().find(|row| row.employee == id) {
        Some(row) => row.clone(),
        None => EnteredRow::of(id),
    };
    row.manual |= by_hand.contains(&id);
    let r = row.to_row();
    if row.manual { r } else { derived_row(r, id) }
}
