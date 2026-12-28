//! The plan of a month of the volume people: hires, vacations, sick leaves, the March raise and the
//! dismissals, all from the stream `payroll.plan`. The order of the steps and of the draws in them
//! is the content of the demo base: another order makes another company.

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate, Weekday};
use module_sdk_ledger::demo::vol::VolStaff;
use module_sdk_ledger::demo::{Demo, DemoRng};
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, TypedRow};

use super::super::Profile;
use super::advance::advance_day;
use super::{Event, State, next_working_day, on_staff, unused_days, working_days};
use crate::domain::count::Tally;
use crate::hr::documents::vacation::{Vacation, VacationHeader, VacationKind};

/// Hires by month, per mille of the mean.
const HIRE_SEASON: [u32; 12] = [
    900, 1100, 1250, 1100, 1000, 900, 750, 900, 1300, 1100, 1000, 700,
];
/// The parts of the annual vacation by month, per mille of the year (45 % in June–August).
const VACATION_SEASON: [u32; 12] = [50, 40, 50, 60, 90, 150, 170, 130, 70, 60, 50, 80];
/// The vacation parts a year of an employee, per mille (one or two parts).
const VACATION_PARTS: u32 = 1600;
/// September, the first month of the year that catches up with the vacations ([`MonthPlan::vacations`]).
const AUTUMN: usize = 8;
/// The indivisible part of the annual vacation (ч. 1 ст. 12 Закону «Про відпустки»).
const MAIN_PART: u32 = 14;
/// The annual main vacation of a working year (ч. 1 ст. 6 Закону «Про відпустки»).
const ANNUAL_DAYS: u32 = 24;
/// The chance of a vacation in a month of the autumn of a person who has not had the main part.
const AUTUMN_CHANCE: u32 = 600;
/// The employees that fall ill in a month, per mille.
const SICK_SEASON: [u32; 12] = [90, 90, 75, 60, 45, 35, 35, 35, 50, 60, 75, 80];

/// `per_mille × factor / 1000` events, the fraction by chance.
fn count(rng: &mut DemoRng, milli: u64) -> Result<u32> {
    let part = |n: u64| u32::try_from(n).map_err(|e| Error::internal(format!("демо: {e}")));
    let whole = part(milli / 1000)?;
    Ok(whole + u32::from(rng.chance(part(milli % 1000)?)))
}

/// The month being planned.
struct MonthPlan<'a> {
    state: &'a mut State,
    rng: DemoRng,
    /// The people on the staff on the day of the plan (hired, not dismissed), in the order of the
    /// list.
    staff: Vec<&'a VolStaff>,
    today: NaiveDate,
    period: Period,
    /// The working days from today to the end of the month.
    days: Vec<NaiveDate>,
    /// What is already planned for an employee this month: from, to.
    taken: BTreeMap<Id, Vec<(NaiveDate, NaiveDate)>>,
    /// The days of the annual vacations given before today ([`granted_days`]).
    granted: BTreeMap<Id, u32>,
}

pub(super) fn plan(
    demo: &mut Demo<'_, '_>,
    profile: &Profile,
    state: &mut State,
    today: NaiveDate,
) -> Result<()> {
    let period = Period::of(today);
    state.period = Some(period);
    state.events.clear();
    let everybody: Vec<VolStaff> = demo.vol()?;
    let staff = on_staff(&everybody, today);
    if staff.is_empty() {
        return Ok(());
    }
    let mut plan = MonthPlan {
        state,
        rng: demo.rng("payroll.plan"),
        staff,
        today,
        period,
        days: working_days(today, period.last_day()),
        taken: BTreeMap::new(),
        granted: granted_days(demo)?,
    };
    plan.hires(profile)?;
    plan.vacations();
    plan.sick_leaves();
    plan.raises();
    plan.dismissals(demo, profile)?;
    // Ordered by date; events of one day stay in the order they were planned.
    plan.state.events.sort_by_key(Event::date);
    Ok(())
}

impl MonthPlan<'_> {
    /// The index of the month in the tables of the seasons.
    fn month(&self) -> usize {
        usize::from(self.period.month_of().index0())
    }

    fn headcount(&self) -> u64 {
        self.staff.iter().count_in()
    }

    /// The Mondays of the month at least `days` days after today.
    fn mondays_after(&self, days: i64) -> Vec<NaiveDate> {
        self.days
            .iter()
            .copied()
            .filter(|d| d.weekday() == Weekday::Mon && *d - Duration::days(days) >= self.today)
            .collect()
    }

    fn free(&self, employee: Id, from: NaiveDate, to: NaiveDate) -> bool {
        self.state.free_from(employee, from)
            && self
                .taken
                .get(&employee)
                .is_none_or(|v| v.iter().all(|(f, t)| to < *f || from > *t))
    }

    fn take(&mut self, employee: Id, from: NaiveDate, to: NaiveDate) {
        self.taken.entry(employee).or_default().push((from, to));
    }

    /// The order on the Friday before a Monday of the month.
    fn hires(&mut self, profile: &Profile) -> Result<()> {
        let milli =
            self.headcount() * u64::from(profile.hires) * u64::from(HIRE_SEASON[self.month()]);
        let hires = count(&mut self.rng, milli / 12_000)?;
        let starts = self.mondays_after(3);
        for _ in 0..hires {
            if let Some(start) = self.rng.pick(&starts).copied() {
                self.state.events.push(Event::Hire {
                    date: start - Duration::days(3),
                    start,
                });
            }
        }
        Ok(())
    }

    /// Vacations from a Monday at least a week after today, the order a week before.
    fn vacations(&mut self) {
        let m = self.month();
        let starts = self.mondays_after(7);
        let season_chance = VACATION_PARTS * VACATION_SEASON[m] / 1000;
        for s in self.staff.clone() {
            let employee = s.employee;
            let behind =
                m >= AUTUMN && self.state.used_in(employee, self.period.year()) < MAIN_PART;
            let chance = if behind { AUTUMN_CHANCE } else { season_chance };
            if s.hired + Duration::days(183) > self.today || !self.rng.chance(chance) {
                continue;
            }
            let Some(start) = self.rng.pick(&starts).copied() else {
                continue;
            };
            let left = 24u32.saturating_sub(self.state.used_in(employee, start.year()));
            let wanted = if self.rng.chance(250) {
                24
            } else if behind {
                MAIN_PART
            } else {
                // saturate: the list of the lengths is not empty
                self.rng.pick(&[14u32, 14, 10, 7]).map_or(14, |days| *days)
            };
            // Never beyond the working years begun: a person hired in February has one working year
            // both in December and in the January after it (ст. 6, 10 Закону «Про відпустки»).
            let had = match self.granted.get(&employee) {
                Some(days) => *days,
                None => 0,
            };
            let Some(of_years) = annual_right(s.hired, start).checked_sub(had) else {
                continue;
            };
            let days = wanted.min(left).min(of_years);
            if days < 3 {
                continue;
            }
            let date = start - Duration::days(7);
            let end = start + Duration::days(i64::from(days) - 1);
            if !self.free(employee, date, end) {
                continue;
            }
            self.take(employee, date, end);
            self.state.events.push(Event::Vacation {
                date,
                employee,
                start,
                days,
            });
        }
    }

    /// Sick leaves of 3–5 days within the month; the document is entered on the next working day.
    fn sick_leaves(&mut self) {
        let last = self.period.last_day();
        let starts: Vec<NaiveDate> = self
            .days
            .iter()
            .copied()
            .filter(|d| *d + Duration::days(8) <= last)
            .collect();
        let chance = SICK_SEASON[self.month()];
        for s in self.staff.clone() {
            if !self.rng.chance(chance) {
                continue;
            }
            let Some(start) = self.rng.pick(&starts).copied() else {
                continue;
            };
            // п. 27 Порядку № 1266: the benefit of a person employed for less than a calendar month
            // is entered by hand, so the demo database makes no such sick leave.
            if s.hired > dates::add_months(start, -1) {
                continue;
            }
            let end = start + Duration::days(self.rng.range(2, 4));
            let date = next_working_day(end);
            if date > last || !self.free(s.employee, start, date) {
                continue;
            }
            self.take(s.employee, start, date);
            self.state.events.push(Event::Sick {
                date,
                employee: s.employee,
                start,
                end,
            });
        }
    }

    /// March: the yearly raise on the first working day.
    fn raises(&mut self) {
        let (3, Some(first)) = (self.period.month(), self.days.first().copied()) else {
            return;
        };
        for s in &self.staff {
            if s.hired + Duration::days(183) <= first && self.rng.chance(600) {
                self.state.events.push(Event::Raise {
                    date: first,
                    employee: s.employee,
                    per_mille: self.rng.range_u32(1050, 1120),
                });
            }
        }
    }

    /// Dismissals come after four months of work, on the day of the advance: the final salary for
    /// the days of the month is the person's row in the accrual of the first half
    /// ([`super::advance::advance`]), and the program accepts only one such accrual a month.
    fn dismissals(&mut self, demo: &mut Demo<'_, '_>, profile: &Profile) -> Result<()> {
        let headcount = self.headcount();
        let planned = count(
            &mut self.rng,
            headcount * u64::from(profile.dismissals) / 12,
        )?;

        // One person always stays.
        let dismissals = u64::from(planned).min(headcount.saturating_sub(1));
        let date = advance_day(self.period)?;
        if date < self.today {
            return Ok(());
        }
        let (first, last) = (self.period.first_day(), self.period.last_day());
        let mut leaving: Vec<Id> = Vec::new();
        for _ in 0..dismissals {
            // Nobody away in the month: the final salary is that of the working days; nobody who
            // took more vacation days than earned by the day ([`unused_days`]) — the payroll of
            // the month would take the pay of the unearned days back (ст. 127 КЗпП) after the
            // final settlement paid the month in full (`payroll.no_overpayment`).
            let mut candidates: Vec<Id> = self
                .staff
                .iter()
                .filter(|s| {
                    s.hired + Duration::days(120) <= date
                        && !leaving.contains(&s.employee)
                        && self.free(s.employee, first, last)
                })
                .map(|s| s.employee)
                .collect();
            while let Some(employee) = self.rng.pick(&candidates).copied() {
                candidates.retain(|e| *e != employee);
                if unused_days(demo, employee, date)? < 1 {
                    continue;
                }
                leaving.push(employee);
                self.take(employee, date, last);
                self.state.events.push(Event::Dismissal { date, employee });
                break;
            }
        }

        Ok(())
    }
}

/// The calendar days of the annual vacations posted so far, by employee. The public holidays within
/// a vacation are counted too, so the sum is never below the days the program counts as used.
fn granted_days(demo: &Demo<'_, '_>) -> Result<BTreeMap<Id, u32>> {
    let f = VacationHeader::F;
    let docs = demo.ctx.read().all_documents(&DocFilter {
        org: Some(demo.org),
        types: Some(vec![Vacation::CODE.into()]),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ..Default::default()
    })?;
    let mut granted: BTreeMap<Id, u32> = BTreeMap::new();
    for d in &docs {
        if d.header.read(f.vacation_kind)? != Some(VacationKind::Annual) {
            continue;
        }
        if let (Some(employee), Some(from), Some(to)) = (
            d.header.read(f.employee)?,
            d.header.read(f.start_date)?,
            d.header.read(f.end_date)?,
        ) {
            let days = u32::try_from((to - from).num_days() + 1)
                .map_err(|_| Error::internal("відпустка закінчується до початку"))?;
            *granted.entry(employee.id()).or_default() += days;
        }
    }
    Ok(granted)
}

/// The days of the annual vacation of the working years begun by `start` of a person hired on
/// `hired`: the vacation of the running working year may be given in advance (ст. 6, 10 Закону «Про
/// відпустки»).
fn annual_right(hired: NaiveDate, start: NaiveDate) -> u32 {
    let mut years = 1u32;
    while dates::checked_add_years(hired, years).is_some_and(|a| a <= start) {
        years += 1;
    }
    years * ANNUAL_DAYS
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A person hired on 24.02.2025 begins the second working year on 24.02.2026, not in January:
    /// 24 days for a vacation from 09.02.2026, 48 for one from 02.03.2026.
    #[test]
    fn the_annual_right_grows_on_the_anniversary_of_the_hire() {
        let d = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).expect("a date");
        let hired = d(2025, 2, 24);
        assert_eq!(annual_right(hired, d(2025, 12, 1)), 24);
        assert_eq!(annual_right(hired, d(2026, 2, 9)), 24);
        assert_eq!(annual_right(hired, d(2026, 2, 24)), 48);
        assert_eq!(annual_right(hired, d(2026, 3, 2)), 48);
    }
}
