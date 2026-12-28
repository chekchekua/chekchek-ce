//! «Заповнити» of «Облік часу за об'єктами витрат»: every employee with hours worked in the
//! timesheet of the month gets a row with the hours that no row of this document and no other
//! posted document has allocated. The rows with a cost object or a direction stay as they are; the
//! rows without both are written again, so a second fill adds nothing twice.

use std::collections::BTreeSet;

use module_sdk_ledger::kernel::Hours;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, TypedRow};

use super::hours::{WorkedHours, allocated_elsewhere, total};
use super::{TimeAllocationHeader, TimeAllocationRow, TimeAllocationTables};
use crate::hr::documents::time_sheet::cells::Planner;

/// Fills the rows of `doc` from the posted timesheets of its month.
pub fn fill(ctx: &dyn BoundedReads, doc: &mut Document) -> Result<()> {
    let h = TimeAllocationHeader::F;
    let Some(period) = doc.header.read(h.period)? else {
        return Err(Error::field(h.period.name(), "Вкажіть місяць"));
    };
    let division = doc.header.read(h.division)?.map(|d| d.id());
    let worked = WorkedHours::load(ctx, &doc.org, period)?;
    let staff = Planner::load(ctx, &doc.org, period)?.employees(period, division)?;
    let ids: BTreeSet<Id> = staff.iter().map(|(e, _)| e.id).collect();
    let mut other = allocated_elsewhere(ctx, doc, period, &ids)?;

    let f = TimeAllocationRow::F;
    let table = TimeAllocationTables::F.rows.name();
    let mut rows = Vec::new();
    for row in doc.rows(table) {
        let allocated = row.read(f.cost_object)?.is_some() || row.read(f.direction)?.is_some();
        let kept = match row.read(f.employee)? {
            // An employee the fill does not cover keeps the row.
            Some(e) => allocated || !ids.contains(&e.id()) || row.read(f.work_content)?.is_some(),
            None => false,
        };
        if kept {
            rows.push(row.clone());
        }
    }
    for (emp, _) in &staff {
        let Some(days) = worked.of(&emp.id) else {
            continue;
        };
        let mut left = total(days);
        for (_, hours) in other.remove(&emp.id).into_iter().flatten() {
            left -= hours;
        }
        for row in &rows {
            if row.read(f.employee)?.is_some_and(|e| e.id() == emp.id) {
                left -= row.read_or_default(f.hours)?;
            }
        }
        if left > Hours::ZERO {
            let mut row = Row::new();
            row.write(f.employee, Ref::new(emp.id));
            row.write(f.hours, left);
            rows.push(row);
        }
    }
    doc.tables.insert(table.into(), rows);
    Ok(())
}
