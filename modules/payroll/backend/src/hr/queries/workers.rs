//! The workers of a month for the statistical forms:
//! `module_sdk_ledger::ports::Staffing::month_workers` (№ 1-підприємництво розд. III гр. 1, розд.
//! VI ряд. 600, 601). It gives every person of the organization with the days, the full-time
//! equivalent and the hours worked, by the rules of the Інструкція зі статистики кількості
//! працівників (наказ Держкомстату від 28.09.2005 № 286).
//!
//! * The staff (`MAIN`): the calendar days on the list, the same days as in the average number of
//!   staff of [`crate::hr::queries::headcount`] (a day off takes the number of the previous working
//!   day, п. 3.2.1; women on maternity and child care leave are not on the list, п. 3.2.2); a
//!   person with several main records counts once a day by any of them
//!   ([`crate::hr::queries::staff_days`]). The full-time equivalent (розд. 4, п. 4.2): the paid
//!   working days (those worked, paid vacations and time paid by the average, such as business
//!   trips) × the rate, divided by the working days of the month; the days of temporary disability
//!   and the leaves without pay are not paid time (п. 4.2.2). The hours worked are those of № 1-ПВ
//!   ряд. 1060 ([`crate::payroll::labour_facts`]: the codes of the timesheet П-5 with the business
//!   trips; Роз'яснення до № 1-підприємництво, розд. VII п. 2, XIII); a month before the start of
//!   the books has none, and there is no estimate by the calendar.
//! * An external combined job (`EXTERNAL_COMBO`, п. 3.3): the days of the employment as whole
//!   units, a day off with the number of the previous working day (п. 3.3 абз. 3: «Кількість
//!   працівників за вихідний або святковий і неробочий день ураховується на рівні робочого дня, що
//!   їм передував»: dismissed on Friday, still counted on Saturday and Sunday); the equivalent and
//!   the hours are computed as for the staff, by its paid time (п. 4.2).
//! * A civil-law contract (`GPH`) or a gig contract (`GIG`, a civil-law contract by п. 1 ч. 1 ст. 1
//!   Закону № 1667-IX): the days on which the contracts of the catalog «Договори ЦПХ» are in force,
//!   as whole units (п. 3.3); without a contract, the dates of the card. A day off takes the number
//!   of the previous working day (п. 3.3 абз. 1: «аналогічно» п. 3.2, п. 3.2.1 абз. 2; абз. 3),
//!   which may lie in the previous month: a contract until Friday is still counted on Saturday and
//!   Sunday, and one from Saturday is counted from Monday (the same as ряд. 7040 of № 1-ПВ). The
//!   equivalent is the calendar days in force divided by the days of the month (п. 4.4.2); the
//!   hours are the working days in force × 8 (the norm of the enterprise, Роз'яснення Держстату до
//!   № 1-підприємництво, розд. VII.2). A person who is on the staff of the same employer is not
//!   counted among the contracts on the days on the staff list (п. 2.6.2 абз. 2: «враховується в
//!   обліковій та середньообліковій кількості працівників один раз за місцем основної роботи та не
//!   враховується у кількості працюючих за цивільно-правовими договорами»), and a day off takes the
//!   staff list of the previous working day; the equivalent and the hours of the contract remain:
//!   the calendar days in force (п. 4.4.2).
//!
//! An internal combined job is the same person as the main record: it is not counted again.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::NaiveDate;
use module_sdk_ledger::kernel::{DailyHours, Exact, WorkingDays};
use module_sdk_ledger::ports::{WorkerKind, WorkerMonth};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::year_frame::YearFrame;

use crate::domain::count::Tally;
use crate::hr::documents::time_sheet::Timesheets;
use crate::hr::model::calendar::days;
use crate::hr::model::catalogs::employee::{Employee, EmploymentType};
use crate::hr::model::catalogs::work_schedule::five_day_hours;
use crate::hr::model::norms::keys as norms;
use crate::hr::queries::employment::{AbsenceKind, Timeline};
use crate::hr::queries::staff_days::{Card, ListRule, StaffRules};
use crate::payroll::{LabourFacts, labour_facts};

/// The workers of `org` in the month `p`.
pub fn month_workers(ctx: &dyn PostingReads, org: &Id, p: Period) -> Result<Vec<WorkerMonth>> {
    let month = WorkMonth::load(ctx, org, p)?;
    let mut out = Vec::new();
    let mut staff_persons: BTreeSet<String> = BTreeSet::new();
    let mut contract_persons: BTreeSet<(String, bool)> = BTreeSet::new();
    for record in &month.records {
        let (emp, _) = record;
        match emp.employment {
            EmploymentType::Gph | EmploymentType::Gig => {
                if let Some(worker) = month.contractor(record)
                    && contract_persons.insert((emp.person_key(), worker.gig))
                {
                    out.push(worker);
                }
            }
            EmploymentType::InternalCombo => {}
            EmploymentType::Main => {
                if staff_persons.insert(emp.person_key()) {
                    out.extend(month.staff_member(emp));
                }
            }
            EmploymentType::ExternalCombo => out.extend(month.external_combined(record)),
        }
    }
    Ok(out)
}

type EmployeeRecord = (Employee, Timeline);

/// The data of the month that the workers are counted by.
struct WorkMonth {
    period: Period,
    /// A day off at the start of the month takes the previous working day, which may be in the
    /// previous month, so the contracts and the staff list are known from that day.
    since: NaiveDate,
    rules: StaffRules,
    records: Vec<EmployeeRecord>,
    sheets: Timesheets,
    /// The hours of the staff (those of № 1-ПВ ряд. 1060, `stat::hours::month_hours`).
    facts: LabourFacts,
    /// The days of the contracts of «Договори ЦПХ» from `since`, by employee.
    contracts: HashMap<Id, BTreeSet<NaiveDate>>,
    /// The days from `since` on which each person is on the staff list, that is, has an employed
    /// main record (п. 2.6.2 абз. 2: not counted again among the civil-law contracts).
    on_staff: HashMap<String, BTreeSet<NaiveDate>>,
    /// The hours of a working day of the five-day week of the normal working time (ч. 1 ст. 50
    /// КЗпП, `hr.week_hours_normal`: 40 / 5 = 8).
    hours_per_day: DailyHours,
    /// Whether the month is before the start of the books: the program has no records of the time
    /// worked in it.
    before_books: bool,
}

/// The working days of the month weighted by the rate of the terms (a free decimal: 0,5 of a day).
#[derive(Default)]
struct WorkedDays {
    paid: Exact,
    worked: Exact,
    /// Whether the worker was employed on a day of the month.
    employed: bool,
}

impl WorkMonth {
    fn load(ctx: &dyn PostingReads, org: &Id, period: Period) -> Result<Self> {
        let rules = StaffRules::load(ctx, org)?;
        let sheets = Timesheets::load(ctx, org, None)?;
        let since = rules.first_read_day(period);
        let facts = labour_facts(ctx, org, period)?;
        let contracts = contract_days(&facts.contracts, since, period.last_day());
        let day_hours =
            five_day_hours(norms::WEEK_HOURS_NORMAL.on(ctx, period.first_day())?).value();
        let hours_per_day = DailyHours::new(day_hours)
            .map_err(|e| Error::internal(format!("годин у робочому дні {day_hours}: {e}")))?;
        let records = Employee::list(ctx, org)?
            .into_iter()
            .map(|emp| Timeline::load(ctx, org, &emp).map(|tl| (emp, tl)))
            .collect::<Result<Vec<_>>>()?;
        let before_books = YearFrame::of_date(ctx, org, period.last_day())?
            .accounting_start()
            .is_some_and(|start| period.last_day() < start);
        Ok(WorkMonth {
            period,
            since,
            rules,
            on_staff: employed_days(&records, since, period.last_day()),
            records,
            sheets,
            facts,
            contracts,
            hours_per_day,
            before_books,
        })
    }

    /// A person under a civil-law or a gig contract; none if no day of the contract counts in the
    /// month.
    fn contractor(&self, (emp, tl): &EmployeeRecord) -> Option<WorkerMonth> {
        let (p, cal) = (self.period, self.rules.calendar());
        let in_force_since: BTreeSet<NaiveDate> = match self.contracts.get(&emp.id) {
            Some(d) => d.clone(),
            None => tl
                .clip(self.since, p.last_day())
                .into_iter()
                .flat_map(|(from, to, _)| days(from, to))
                .collect(),
        };
        let on_staff = self.on_staff.get(&emp.person_key());

        // п. 3.3 абз. 1, 3: a day off at the level of the previous working day; п. 2.6.2: a day on
        // which the person is on the staff list is not counted.
        let listed_days = self
            .rules
            .non_staff_days(
                p,
                |w| in_force_since.contains(&w),
                |w| on_staff.is_some_and(|s| s.contains(&w)),
            )
            .iter()
            .tally();

        // The calendar days of the month in force (п. 4.4.2: for the equivalent and the hours).
        let in_force: BTreeSet<NaiveDate> =
            in_force_since.range(p.first_day()..).copied().collect();

        // A contract until the last Friday of the previous month: the weekend at the start of the
        // month is still counted, with no time worked.
        if in_force.is_empty() && listed_days == 0 {
            return None;
        }
        let working = in_force
            .iter()
            .filter(|d| cal.is_working_day(**d))
            .working_days();
        Some(WorkerMonth {
            employee: emp.id,
            kind: WorkerKind::CivilContract,
            gig: emp.employment == EmploymentType::Gig,
            listed_days,
            fte: Exact::new(Decimal::from(in_force.iter().tally()) / Decimal::from(p.days())),
            worked_hours: Exact::new((working * self.hours_per_day).value()),
        })
    }

    /// A person of the staff, by all the main records of the person (a rehire on a new card).
    fn staff_member(&self, emp: &Employee) -> Option<WorkerMonth> {
        let person = emp.person_key();
        let records: Vec<&EmployeeRecord> = self
            .records
            .iter()
            .filter(|(e, _)| e.is_main() && e.person_key() == person)
            .collect();
        let cards: Vec<Card<'_>> = records
            .iter()
            .map(|(e, timeline)| Card {
                employee: &e.id,
                timeline,
            })
            .collect();
        let listed_days = self
            .rules
            .staff_days(ListRule::Instruction286, &cards, self.period)
            .iter()
            .tally();
        let worked = self.worked_days(&records);
        // The hours are those of № 1-ПВ ряд. 1060 (one function, `month_hours`).
        let hours = Exact::new(self.facts.hours.worked(|p| p == person).value());
        self.employed(emp, WorkerKind::Staff, listed_days, &worked, hours)
    }

    /// An external combined job, on its own record. п. 3.3 абз. 3: a day off takes the number of
    /// the previous working day.
    fn external_combined(&self, record: &EmployeeRecord) -> Option<WorkerMonth> {
        let (emp, tl) = record;
        let listed_days = self
            .rules
            .non_staff_days(self.period, |w| tl.terms_on(w).is_some(), |_| false)
            .iter()
            .tally();
        let worked = self.worked_days(&[record]);
        let hours = Exact::new(worked.worked.decimal() * self.hours_per_day.value());
        self.employed(
            emp,
            WorkerKind::ExternalCombined,
            listed_days,
            &worked,
            hours,
        )
    }

    /// An employee; none if no day counts in the month. One dismissed on the last Friday of the
    /// previous month is still counted on the weekend at the start of the month (п. 3.2.1, 3.3),
    /// with no time worked.
    fn employed(
        &self,
        emp: &Employee,
        kind: WorkerKind,
        listed_days: i64,
        days: &WorkedDays,
        hours: Exact,
    ) -> Option<WorkerMonth> {
        if !days.employed && listed_days == 0 {
            return None;
        }
        let norm = self.rules.calendar().month_working(self.period);
        Some(WorkerMonth {
            employee: emp.id,
            kind,
            gig: false,
            listed_days,
            fte: if norm.is_zero() {
                Exact::ZERO
            } else {
                Exact::new(days.paid.decimal() / Decimal::from(norm.get()))
            },
            // There is no estimate before the start of the books: the form names the months that
            // the program has no records of.
            worked_hours: if self.before_books {
                Exact::ZERO
            } else {
                hours
            },
        })
    }

    /// The paid and the worked days of the records of one worker.
    fn worked_days(&self, records: &[&EmployeeRecord]) -> WorkedDays {
        let mut out = WorkedDays::default();
        for (emp, tl) in records {
            self.add_record(&mut out, emp, tl);
        }
        out
    }

    fn add_record(&self, out: &mut WorkedDays, emp: &Employee, tl: &Timeline) {
        let (absences, cal) = (self.rules.absences(), self.rules.calendar());
        let days = |n: u32| WorkingDays::new(i64::from(n));
        let segments = tl.clip(self.period.first_day(), self.period.last_day());
        out.employed |= !segments.is_empty();

        let (mut worked, mut vacations) = (Exact::ZERO, Exact::ZERO);
        let mut trip_days = 0_i64;
        for (from, to, terms) in &segments {
            let of_kind = |kind: AbsenceKind| {
                days(absences.working_days_of(&emp.id, *from, *to, cal, |k| k == kind))
            };
            let weighted = |d: WorkingDays| Exact::new(Decimal::from(d.get()) * terms.rate.value());
            let absent = days(absences.absent_working_days(&emp.id, *from, *to, cal));
            let trip = of_kind(AbsenceKind::AveragePaid);
            worked += weighted(cal.working(*from, *to) - absent + trip);
            vacations += weighted(of_kind(AbsenceKind::PaidVacation));
            trip_days += trip.get();
        }
        // The timesheet replaces the computed days worked of the month. A business trip is worked
        // time (Роз'яснення до № 1-підприємництво, розд. VII п. 2: «…період службових
        // відряджень…»), whichever column of the timesheet holds it.
        if let Some(sheet_days) = self.sheets.worked(&emp.id, self.period) {
            let rate = segments
                .last()
                // saturate: a timesheet of an employee with no terms in the month is at the full rate
                .map_or(Decimal::ONE, |(_, _, t)| t.rate.value());
            worked = Exact::new(Decimal::from(i64::from(sheet_days) + trip_days) * rate);
        }
        out.worked += worked;
        out.paid += worked + vacations;
    }
}

/// The days from `since` to `until` on which each person has an employed main record.
fn employed_days(
    records: &[EmployeeRecord],
    since: NaiveDate,
    until: NaiveDate,
) -> HashMap<String, BTreeSet<NaiveDate>> {
    let mut out: HashMap<String, BTreeSet<NaiveDate>> = HashMap::new();
    for (emp, tl) in records.iter().filter(|(emp, _)| emp.is_main()) {
        out.entry(emp.person_key())
            .or_default()
            .extend(days(since, until).filter(|d| tl.terms_on(*d).is_some()));
    }
    out
}

/// The calendar days from `since` to `until` on which the contracts of «Договори ЦПХ» are in force,
/// by employee.
fn contract_days(
    contracts: &BTreeMap<Id, Vec<(NaiveDate, NaiveDate)>>,
    since: NaiveDate,
    until: NaiveDate,
) -> HashMap<Id, BTreeSet<NaiveDate>> {
    contracts
        .iter()
        .map(|(emp, spans)| {
            let set = spans
                .iter()
                .flat_map(|(from, to)| days((*from).max(since), (*to).min(until)))
                .collect();
            (*emp, set)
        })
        .collect()
}
