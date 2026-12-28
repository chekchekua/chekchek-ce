//! What every step of [`TaxCalc::build`](super::TaxCalc::build) reads: the month of the report
//! ([`ReportMonth`]) and the employees with their cards ([`Staff`]), each read once.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use module_sdk_ledger::prelude::*;

use crate::hr::{Absences, Employee, PersonInfo, Timeline, calendar_days};
use crate::payroll::model::catalogs::accrual_kind::Kinds;

/// The month of the report and the catalogs its rows are read with.
#[derive(Clone, Copy)]
pub(super) struct ReportMonth<'a, 'r> {
    pub ctx: &'a ReadCtx<'r>,
    pub org: &'a Id,
    pub p: Period,
    pub kinds: &'a Kinds,
    pub absences: &'a Absences,
}

/// An employee record with the card of its individual and its employment.
pub(super) struct StaffRecord {
    pub emp: Employee,
    pub info: PersonInfo,
    pub tl: Timeline,
}

impl StaffRecord {
    fn of(ctx: &ReadCtx<'_>, org: &Id, emp: Employee) -> Result<Self> {
        let info = PersonInfo::of(ctx, &emp)?;
        let tl = Timeline::load(ctx, org, &emp)?;
        Ok(StaffRecord { emp, info, tl })
    }

    /// Whether the person has a disability on the last day of `month`.
    pub fn disabled_in(&self, month: Period) -> bool {
        self.info.disabled_on(&self.emp, month.last_day())
    }
}

/// The calendar days of `month` in labour relations.
pub(super) fn employed_days(tl: &Timeline, month: Period) -> u32 {
    tl.clip(month.first_day(), month.last_day())
        .iter()
        .map(|(from, to, _)| calendar_days(*from, *to))
        .sum()
}

/// The employees of the report.
pub(super) struct Staff<'a, 'r> {
    ctx: &'a ReadCtx<'r>,
    org: &'a Id,
    records: BTreeMap<Id, StaffRecord>,
}

impl<'a, 'r> Staff<'a, 'r> {
    pub fn new(ctx: &'a ReadCtx<'r>, org: &'a Id) -> Self {
        Staff {
            ctx,
            org,
            records: BTreeMap::new(),
        }
    }

    /// The record of an employee, read on the first call.
    pub fn load(&mut self, id: &Id) -> Result<&StaffRecord> {
        Ok(match self.records.entry(*id) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(slot) => {
                let emp = Employee::load(self.ctx, id)?;
                slot.insert(StaffRecord::of(self.ctx, self.org, emp)?)
            }
        })
    }

    /// The record of an employee whose rows the report already has.
    pub fn get(&self, id: &Id) -> Result<&StaffRecord> {
        self.records.get(id).ok_or_else(|| {
            Error::internal(format!(
                "податковий розрахунок: працівника {id} не прочитано"
            ))
        })
    }
}
