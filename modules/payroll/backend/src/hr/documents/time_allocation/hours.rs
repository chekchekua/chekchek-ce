//! The hours an employee can allocate: those worked by the posted timesheets of the month, less
//! those that other posted documents have allocated already.
//!
//! The hours worked are the codes Р, РС, НУ, РВ and ВД of П-5 (наказ № 489), the same as in the
//! statistics on labour; ВЧ and РН are a part of them. A business trip without hours takes those of
//! the schedule at the rate of the terms.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use module_sdk_ledger::kernel::Hours;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::{TIME_ALLOCATION, TimeAllocationRow, TimeAllocationTables};
use crate::hr::documents::time_sheet::cells::{Cell, Planner, effective_cells, is_v2};
use crate::hr::documents::time_sheet::{TIMESHEET_DOC, TimesheetHeader};
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::catalogs::time_code::{self, ExtraHours, TimeBucket};
use crate::hr::queries::employment::Timeline;

/// The hours of one employee by day.
pub type ByDay = BTreeMap<NaiveDate, Hours>;

/// The hours worked in a month by the posted timesheets, by employee and day.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkedHours(BTreeMap<Id, ByDay>);

impl WorkedHours {
    /// The hours of `period` in `org`. A timesheet of totals (without marks by day) has no hours.
    pub fn load(ctx: &dyn BoundedReads, org: &Id, period: Period) -> Result<Self> {
        let docs = ctx.posted_documents_of_period(org, &[TIMESHEET_DOC], period, period)?;
        let mut out = WorkedHours::default();
        let mut trips = Vec::new();
        for doc in docs.iter().filter(|d| is_v2(d)) {
            if doc.header.read(TimesheetHeader::F.period)? != Some(period) {
                continue;
            }
            for cell in effective_cells(ctx, doc)? {
                match worked_in(&cell) {
                    Worked::Hours(h) => out.add(&cell, h),
                    Worked::Schedule => trips.push(cell),
                    Worked::No => {}
                }
            }
        }
        if !trips.is_empty() {
            let planner = Planner::load(ctx, org, period)?;
            for cell in trips {
                let Some(emp) = Employee::load_opt(ctx, &cell.employee)? else {
                    continue;
                };
                let tl = Timeline::load(ctx, org, &emp)?;
                out.add(&cell, planner.rated_hours(&emp, &tl, cell.date));
            }
        }
        Ok(out)
    }

    fn add(&mut self, cell: &Cell, hours: Hours) {
        *self
            .0
            .entry(cell.employee)
            .or_default()
            .entry(cell.date)
            .or_insert(Hours::ZERO) += hours;
    }

    /// The hours of an employee by day; `None` without a timesheet of the employee.
    pub fn of(&self, employee: &Id) -> Option<&ByDay> {
        self.0.get(employee)
    }

    /// The hours of the month by employee.
    pub fn by_employee(&self) -> impl Iterator<Item = (Id, Hours)> + '_ {
        self.0.iter().map(|(e, days)| (*e, total(days)))
    }
}

/// The hours of all the days.
pub fn total(days: &ByDay) -> Hours {
    days.values().copied().sum()
}

/// What a mark of the timesheet adds to the hours worked.
enum Worked {
    Hours(Hours),
    /// A business trip without hours: the hours of the schedule.
    Schedule,
    No,
}

fn worked_in(cell: &Cell) -> Worked {
    match time_code::bucket_of(&cell.code) {
        Some(
            TimeBucket::Worked | TimeBucket::Weekend | TimeBucket::Extra(ExtraHours::Overtime),
        ) => Worked::Hours(match cell.hours {
            Some(hours) => hours,
            None => Hours::ZERO,
        }),
        Some(TimeBucket::Away) => match cell.hours.filter(|h| h.is_positive()) {
            Some(h) => Worked::Hours(h),
            None => Worked::Schedule,
        },
        // ВЧ and РН are «у тому числі» of the hours of Р.
        Some(TimeBucket::Extra(ExtraHours::Evening | ExtraHours::Night))
        | Some(TimeBucket::Vacation | TimeBucket::Absence)
        | None => Worked::No,
    }
}

/// The hours of the rows of one employee, each with its day (`None`: a row without a day).
pub type RowHours = Vec<(Option<NaiveDate>, Hours)>;

/// The hours of `employees` that the other posted documents of the month hold, by employee.
pub fn allocated_elsewhere(
    ctx: &dyn BoundedReads,
    doc: &Document,
    period: Period,
    employees: &BTreeSet<Id>,
) -> Result<BTreeMap<Id, RowHours>> {
    let mut out: BTreeMap<Id, RowHours> = BTreeMap::new();
    let f = TimeAllocationRow::F;
    let docs = ctx.posted_documents_of_period(&doc.org, &[TIME_ALLOCATION], period, period)?;
    for other in docs.iter().filter(|d| d.id != doc.id) {
        for row in other.rows(TimeAllocationTables::F.rows.name()) {
            let (Some(employee), Some(hours)) = (row.read(f.employee)?, row.read(f.hours)?) else {
                continue;
            };
            if employees.contains(&employee.id()) {
                out.entry(employee.id())
                    .or_default()
                    .push((row.read(f.work_date)?, hours));
            }
        }
    }
    Ok(out)
}
