//! Catalog `hr.work_schedule` («Графіки роботи»), the day of a schedule and the norm of working
//! time.
//!
//! * Five-day week (ст. 50, 52 КЗпП): a working day of the production calendar has `dayHours`
//!   (`weeklyHours / 5`). Six-day week (ст. 52): weekdays have `dayHours` and Saturday has
//!   `saturdayHours`, with `dayHours × 5 + saturdayHours = weeklyHours`.
//! * Under martial law public holidays are working days (ст. 6 Закону № 2136-IX). In peacetime they
//!   are days off (ст. 73 КЗпП), and the working day before them is one hour shorter (ст. 53). Both
//!   rules come from [`Calendar`].
//! * A shift cycle (`cycle`, ст. 58 КЗпП): day `(date − cycleStart) mod N + 1` of the table.
//! * A roster schedule (`roster`) has no hours of its own: the posted shift rosters give them
//!   (`hr::documents::shift_roster`).
//!
//! An employee without a schedule works by the organization's «П'ятиденка 40 год» (`5x40`). An
//! organization without that item (created without the wizard «Нове підприємство», or its code
//! changed) uses the built-in one with the same parameters (`norm hours = working days × 8`).

use std::collections::HashMap;

use chrono::{Datelike, NaiveDate, Weekday};
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel::Hours;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::kernel::ROUNDING;
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    CardDraft, CatalogFields, CatalogInvariants, DocFields, FieldEnum, FieldSet, TypedRow,
};
use rust_decimal_macros::dec;

use crate::domain::count::Tally;
use crate::hr::documents::shift_roster::{Shift, posted_shifts, posted_shifts_of};
use crate::hr::model::calendar::{Calendar, days};
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::catalogs::table_rows;
use crate::hr::model::norms::keys as norms;
use crate::hr::queries::employment::Timeline;
use crate::hr::rules::notices::HrCardNotice;

pub const WORK_SCHEDULE: &str = "hr.work_schedule";
module_sdk_ledger::catalog_kind!(
    /// «Графік роботи».
    pub WorkSchedule = WORK_SCHEDULE
);
/// Code of the default five-day 40-hour schedule of an organization.
pub const FIVE_DAY_CODE: &str = "5x40";
/// Code of the six-day 40-hour schedule (7 hours on weekdays, 5 on Saturday).
pub const SIX_DAY_CODE: &str = "6x40";

/// The kind of a schedule (`work_schedule.kind`).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScheduleKind {
    #[value(code = "FIVE_DAY", label = "П'ятиденний робочий тиждень")]
    FiveDay,
    #[value(code = "SIX_DAY", label = "Шестиденний робочий тиждень")]
    SixDay,
    #[value(code = "CYCLE", label = "Змінний за циклом")]
    Cycle,
    #[value(code = "ROSTER", label = "За графіком змінності")]
    Roster,
}

/// The kinds of the schedules: the values of [`ScheduleKind`].
pub const KINDS: &[(&str, &str)] = ScheduleKind::OPTIONS;

/// Accounting period of the summarized accounting of working time (ст. 61 КЗпП).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AccountingPeriod {
    #[value(code = "MONTH", label = "Місяць")]
    Month,
    #[value(code = "QUARTER", label = "Квартал")]
    Quarter,
    #[value(code = "HALF_YEAR", label = "Півріччя")]
    HalfYear,
    #[value(code = "YEAR", label = "Рік")]
    Year,
}

/// The accounting periods: the values of [`AccountingPeriod`].
pub const ACCOUNTING_PERIODS: &[(&str, &str)] = AccountingPeriod::OPTIONS;

impl AccountingPeriod {
    fn months(self) -> u32 {
        match self {
            AccountingPeriod::Month => 1,
            // not-a-norm: technical: 3 months in a quarter
            AccountingPeriod::Quarter => 3,
            AccountingPeriod::HalfYear => 6,
            AccountingPeriod::Year => 12,
        }
    }

    /// The months of the accounting period that contains `p`.
    pub fn months_of(self, p: Period) -> Vec<Period> {
        let n = self.months();
        let first = (p.month() - 1) / n * n + 1;
        (first..first + n)
            // saturate: the months of the period are within the year of `p`
            .filter_map(|m| Period::new(p.year(), m).ok())
            .collect()
    }

    /// Whether `p` is the last month of its accounting period.
    pub fn is_last_month(self, p: Period) -> bool {
        p.month().is_multiple_of(self.months())
    }
}

/// Norm basis of the summarized accounting.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NormBasis {
    /// The production calendar of the five-day week, scaled by `weeklyHours / 40`.
    #[value(
        code = "CALENDAR40",
        label = "За виробничим календарем п'ятиденки (пропорційно годинам тижня)"
    )]
    Calendar40,
    /// The sum of the hours of the schedule.
    #[value(code = "SCHEDULE", label = "Сума годин графіка")]
    Schedule,
}

/// The norm bases: the values of [`NormBasis`].
pub const NORM_BASES: &[(&str, &str)] = NormBasis::OPTIONS;

/// The week the salaries of the employees of a longer schedule are set for (ч. 7 ст. 6 Закону
/// № 2136-IX: «оплата праці здійснюється у розмірі, збільшеному пропорційно до збільшення норми
/// праці»). Only the employer knows it, so the program does not assume it.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SalaryWeek {
    /// The normal working time of ч. 1 ст. 50 КЗпП: the payroll raises the salary.
    #[value(
        code = "NORMAL",
        label = "Звичайний тиждень (40 год) — програма збільшує оклад"
    )]
    Normal,
    /// The hours of the schedule: the salary is paid as set.
    #[value(
        code = "SCHEDULE",
        label = "Увесь тиждень графіка — оклад уже збільшено"
    )]
    Schedule,
}

module_sdk_ledger::typed_catalog!(WorkSchedule => WorkScheduleData);

/// The card of a work schedule (`work_schedule.data`; [`CycleRow`] holds the shift cycle).
#[derive(CatalogFields, Debug, Clone, PartialEq)]
pub struct WorkScheduleData {
    #[field(
        label = "Вид графіка",
        default_value(json!(ScheduleKind::FiveDay.code())),
        summary
    )]
    pub kind: ScheduleKind,
    /// ч. 1 ст. 50 КЗпП sets 40 hours; under martial law it is up to 60 for critical infrastructure
    /// (ч. 1 ст. 6 Закону № 2136-IX). The type's rules choose the limit.
    #[field(
        label = "Годин на тиждень",
        range(0, 60),
        summary,
        default_value(json!("40")),
        hint = "Не більше 40 (ст. 50 КЗпП); під час воєнного стану для об'єктів критичної інфраструктури — до 60 (ч. 1 ст. 6 Закону № 2136-IX)"
    )]
    pub weekly_hours: Hours,
    #[field(
        label = "Об'єкт критичної інфраструктури (ч. 1 ст. 6 Закону № 2136-IX)",
        default_value(json!(false)),
        hint = "Працівники, зайняті на об'єктах критичної інфраструктури: під час воєнного стану нормальна тривалість — до 60 год на тиждень",
        facet = F_TERMS
    )]
    pub critical_infrastructure: bool,
    /// ч. 7 ст. 6 Закону № 2136-IX: the pay of a longer week grows in proportion to the working
    /// time, when the salary is set for the normal week. Blank: not stated, the payroll warns.
    #[field(
        label = "Оклад установлено за",
        visible_when(Condition::field_in(Self::F.critical_infrastructure, &["true"])),
        hint = "За яку тривалість тижня в наказах установлено оклади працівників цього графіка. За звичайний тиждень — програма збільшує оклад пропорційно нормі: 20 000,00 × 60 / 40 = 30 000,00 (ч. 7 ст. 6 Закону № 2136-IX); за тиждень графіка — нараховує, як у картці",
        facet = F_TERMS
    )]
    pub salary_week: Option<SalaryWeek>,
    /// The former mark that [`WorkScheduleData::salary_week`] replaced. The release that had it
    /// stored `false` in every card without asking, so `false` is not a statement of the
    /// accountant ([`Schedule::salary_week`]).
    #[field(
        label = "Оклади вже збільшено за нормою понад 40 год",
        read_only,
        hidden,
        facet = F_TERMS
    )]
    pub salary_covers_week: Option<bool>,
    #[field(
        label = "Годин у робочий день",
        hint = "П'ятиденка — годин на тиждень / 5; шестиденка — 7",
        facet = F_TERMS
    )]
    pub day_hours: Option<Hours>,
    #[field(
        label = "Годин у суботу",
        hint = "Шестиденка: годин у робочий день × 5 + години суботи = годин на тиждень",
        facet = F_TERMS
    )]
    pub saturday_hours: Option<Hours>,
    #[field(
        label = "Початок циклу",
        hint = "Для змінного графіка: дата першого дня циклу",
        facet = F_TERMS
    )]
    pub cycle_start: Option<NaiveDate>,
    #[field(
        label = "Підсумований облік робочого часу (ст. 61 КЗпП)",
        default_value(json!(false)),
        facet = F_SUMMARIZED
    )]
    pub summarized: bool,
    #[field(
        label = "Обліковий період",
        default_value(json!(AccountingPeriod::Month.code())),
        facet = F_SUMMARIZED
    )]
    pub accounting_period: Option<AccountingPeriod>,
    #[field(
        label = "Норма облікового періоду",
        default_value(json!(NormBasis::Calendar40.code())),
        facet = F_SUMMARIZED
    )]
    pub norm_basis: Option<NormBasis>,
}

// groups; the kind and the weekly hours are the schedule itself
const F_TERMS: &str = "Умови";
const F_SUMMARIZED: &str = "Підсумований облік";

/// A row of «Цикл змін» (`work_schedule.cycle`): the hours of a day of the cycle.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct CycleRow {
    #[field(label = "День циклу")]
    pub day: i64,
    #[field(label = "Годин")]
    pub hours: Option<Hours>,
    #[field(label = "Нічних годин")]
    pub night_hours: Option<Hours>,
    #[field(label = "Вечірніх годин")]
    pub evening_hours: Option<Hours>,
}

/// The table of the cycle of a schedule.
pub const CYCLE: &str = "cycle";

/// The rows of the cycle of a card (a row that is not an object is skipped).
fn cycle_rows(item: &CatalogItem) -> Vec<&Row> {
    table_rows(&item.data, CYCLE).collect()
}

/// The hours in a field of a cycle row (0 if blank); a malformed value is the field's error.
fn row_hours(r: &Row, f: module_sdk_ledger::typed::FieldId<Hours, impl Sized>) -> Result<Hours> {
    r.read_or_default(f)
}

/// One day of a shift cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CycleDay {
    pub hours: Hours,
    pub night: Hours,
    pub evening: Hours,
}

/// Hours of a day by a schedule (full rate).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DayPlan {
    pub hours: Hours,
    pub night: Hours,
    pub evening: Hours,
}

impl DayPlan {
    pub fn is_working(&self) -> bool {
        self.hours.is_positive()
    }
}

/// The working time norm of a range: the days with hours and the hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Norm {
    pub days: u32,
    pub hours: Hours,
}

/// A work schedule (typed view of a `hr.work_schedule` item or the built-in default).
#[derive(Debug, Clone, PartialEq)]
pub struct Schedule {
    pub id: Option<Id>,
    pub code: String,
    pub name: String,
    pub kind: ScheduleKind,
    pub weekly_hours: Hours,
    pub day_hours: Hours,
    pub saturday_hours: Hours,
    pub cycle_start: Option<NaiveDate>,
    pub cycle: Vec<CycleDay>,
    pub summarized: bool,
    pub accounting_period: AccountingPeriod,
    pub norm_basis: NormBasis,
    /// Workers at a critical infrastructure object (ч. 1 ст. 6 Закону № 2136-IX).
    pub critical_infrastructure: bool,
    /// The week the salaries are set for, when the accountant has stated it.
    pub salary_week: Option<SalaryWeek>,
    /// The former mark: `Some(false)` in a card saved without a statement.
    pub salary_covers_week: Option<bool>,
}

impl Schedule {
    /// The built-in five-day week of `weekly` hours (the normal working time of ч. 1 ст. 50 КЗпП,
    /// `hr.week_hours_normal`: «П'ятиденка 40 год»); a day is a fifth of the week.
    pub fn five_day(weekly: Hours) -> Self {
        Schedule {
            id: None,
            code: FIVE_DAY_CODE.into(),
            name: format!("П'ятиденка {} год", weekly.value().normalize()),
            kind: ScheduleKind::FiveDay,
            weekly_hours: Hours::new(weekly.value()),
            day_hours: Hours::new(five_day_hours(weekly).value()),
            saturday_hours: Hours::new(Decimal::ZERO),
            cycle_start: None,
            cycle: Vec::new(),
            summarized: false,
            accounting_period: AccountingPeriod::Month,
            norm_basis: NormBasis::Calendar40,
            critical_infrastructure: false,
            salary_week: None,
            salary_covers_week: None,
        }
    }

    pub fn from_item(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        item: &CatalogItem,
    ) -> Result<Self> {
        let (d, f) = (&item.data, WorkScheduleData::F);

        // The kind and the weekly hours are required (saving fills their defaults on a new card),
        // and saving rejects an unknown code. A card without them or with another code is an error,
        // not a five-day 40-hour week.
        let kind = d.read_req(f.kind)?;
        let weekly = d.read_req(f.weekly_hours)?.value();
        let day_hours = match d.read(f.day_hours)? {
            Some(h) => h.value(),
            // Under ч. 2 ст. 52 КЗпП a six-day week of 40 hours has 7 hours a day.
            None if kind == ScheduleKind::SixDay => norms::SIX_DAY_WEEK_DAY_HOURS_MAX
                // now: a card has no date, so a blank day length takes the norm in force today; the
                // norm has had one version since 1993.
                .on(ctx, ctx.app().today())?
                .value(),
            None => five_day_hours(Hours::new(weekly)).value(),
        };
        let saturday = match d.read(f.saturday_hours)? {
            Some(h) => h.value(),
            // not-a-norm: technical: five working days of a five-day week and five full days of a
            // six-day week (ст. 52 КЗпП names the week, not the number): the definition of a
            // schedule kind.
            None if kind == ScheduleKind::SixDay => weekly - day_hours * dec!(5),
            None => Decimal::ZERO,
        };
        let c = CycleRow::F;
        let mut cycle = Vec::new();
        for r in cycle_rows(item) {
            cycle.push(CycleDay {
                hours: Hours::new(row_hours(r, c.hours)?.value()),
                night: Hours::new(row_hours(r, c.night_hours)?.value()),
                evening: Hours::new(row_hours(r, c.evening_hours)?.value()),
            });
        }

        // The former mark was set by the accountant: a statement.
        let covered = d.read(f.salary_covers_week)?;
        let covers = covered == Some(true);

        Ok(Schedule {
            id: Some(item.id),
            code: item.code.clone(),
            name: item.name.clone(),
            kind,
            weekly_hours: Hours::new(weekly),
            day_hours: Hours::new(day_hours),
            saturday_hours: Hours::new(saturday),
            cycle_start: d.read(f.cycle_start)?,
            cycle,
            // A blank value means the field's default; an unknown code is an error.
            summarized: d.read(f.summarized)?.is_some_and(|b| b),
            accounting_period: d
                .read(f.accounting_period)?
                // saturate: the default period of the field is a month
                .unwrap_or(AccountingPeriod::Month),
            // saturate: the default norm of the field is the 40-hour week
            norm_basis: d.read(f.norm_basis)?.unwrap_or(NormBasis::Calendar40),
            critical_infrastructure: d.read(f.critical_infrastructure)?.is_some_and(|b| b),
            salary_week: d
                .read(f.salary_week)?
                .or(covers.then_some(SalaryWeek::Schedule)),
            salary_covers_week: covered,
        })
    }

    pub fn load(ctx: &dyn module_sdk_ledger::BoundedReads, id: &Id) -> Result<Self> {
        Self::from_item(ctx, &ctx.catalog_item_of(WORK_SCHEDULE, id)?)
    }

    /// The organization's «П'ятиденка 40 год»: its `5x40` item, or else the built-in one with the
    /// normal working time in force today ([`Schedule::five_day`]).
    pub fn org_default(ctx: &dyn module_sdk_ledger::BoundedReads, org: &Id) -> Result<Self> {
        let builtin = || -> Result<Self> {
            Ok(Self::five_day(
                // now: the built-in week belongs to no document, so it takes the norm in force
                // today; the norm hours of a period take the dated one (`Schedules::week_normal`).
                norms::WEEK_HOURS_NORMAL.on(ctx, ctx.app().today())?,
            ))
        };
        if ctx.app().catalog_meta(WORK_SCHEDULE).is_none() {
            return builtin();
        }
        // The organization's schedule, looked up by its code through the index.
        match ctx.catalog_by_org_code(WORK_SCHEDULE, org, FIVE_DAY_CODE)? {
            Some(item) => Self::from_item(ctx, &item),
            None => builtin(),
        }
    }

    /// Hours of a day by the schedule for a full rate (0 for a roster schedule: the shift roster
    /// gives the hours).
    pub fn day(&self, cal: &Calendar, d: NaiveDate) -> DayPlan {
        let short = |h: Decimal| {
            // ст. 53 КЗпП: the day before a public holiday is one hour shorter (peacetime)
            if cal.is_pre_holiday(d) && h > Decimal::ONE {
                h - Decimal::ONE
            } else {
                h
            }
        };
        match self.kind {
            ScheduleKind::FiveDay => DayPlan {
                hours: if cal.is_working_day(d) {
                    Hours::new(short(self.day_hours.value()))
                } else {
                    Hours::new(Decimal::ZERO)
                },
                ..Default::default()
            },
            ScheduleKind::SixDay => {
                let hours = match d.weekday() {
                    Weekday::Sun => Decimal::ZERO,
                    Weekday::Sat => {
                        if cal.is_observed_holiday(d) {
                            Decimal::ZERO
                        } else {
                            short(self.saturday_hours.value())
                        }
                    }
                    Weekday::Mon | Weekday::Tue | Weekday::Wed | Weekday::Thu | Weekday::Fri => {
                        if cal.is_working_day(d) {
                            short(self.day_hours.value())
                        } else {
                            Decimal::ZERO
                        }
                    }
                };
                DayPlan {
                    hours: Hours::new(hours),
                    ..Default::default()
                }
            }
            ScheduleKind::Cycle => {
                let (Some(start), false) = (self.cycle_start, self.cycle.is_empty()) else {
                    return DayPlan::default();
                };
                let offset = (d - start).num_days().rem_euclid(self.cycle.iter().tally());
                // `offset` is a day of the cycle (`0..len`): always found
                let Some(c) = (0..)
                    .zip(&self.cycle)
                    .find_map(|(i, c)| (i == offset).then_some(c))
                else {
                    return DayPlan::default();
                };
                DayPlan {
                    hours: c.hours,
                    night: c.night,
                    evening: c.evening,
                }
            }
            ScheduleKind::Roster => DayPlan::default(),
        }
    }

    /// The norm of `from..=to` for a rate: days with hours and `Σ hours × rate`.
    pub fn norm(&self, cal: &Calendar, from: NaiveDate, to: NaiveDate, rate: Decimal) -> Norm {
        let mut out = Norm::default();
        for d in days(from, to) {
            let p = self.day(cal, d);
            if p.is_working() {
                out.days += 1;
                out.hours += Hours::new(p.hours.value() * rate);
            }
        }
        out.hours = Hours::new(out.hours.value().round_dp_with_strategy(2, ROUNDING));
        out
    }

    /// Norm hours of a month for the full rate, the base of the hourly rate
    /// `salary × rate / normHours`. For `5x40` it is working days × 8.
    pub fn month_hours(&self, cal: &Calendar, p: Period) -> Decimal {
        self.norm(cal, p.first_day(), p.last_day(), Decimal::ONE)
            .hours
            .value()
    }
}

/// An organization's schedules and the shifts of its posted rosters: which schedule an employee
/// works by on a date, and the hours of that day
/// (`schedule_of(emp, date) = workSchedule of the HR order in force, else of the card, else 5x40`).
pub struct Schedules {
    default: Schedule,
    by_id: HashMap<Id, Schedule>,
    shifts: HashMap<(Id, NaiveDate), Shift>,
    /// Employee months that a posted shift roster plans. Its shifts are the timesheet plan whatever
    /// the schedule kind, and a day without a shift is a day off.
    rostered: std::collections::HashSet<(Id, Period)>,
    /// The versions of the normal working time `hr.week_hours_normal` (ч. 1 ст. 50 КЗпП): the
    /// week of the norm basis `calendar40` on the date of a period.
    week_normal: Vec<module_sdk_ledger::NormVersion>,
}

/// Whether the longer week of martial law on `d` is that of the workers at critical infrastructure
/// objects (ч. 2 ст. 6 Закону № 2136-IX as amended by Закон № 2352-IX, which also added the pay in
/// proportion of ч. 7).
pub(crate) fn critical_infrastructure_week(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    d: NaiveDate,
) -> Result<bool> {
    Ok(norms::MARTIAL_WEEK_HOURS_SCOPE.on(ctx, d)?
        == Some(norms::MartialWeekHoursScope::CriticalInfrastructure))
}

impl Schedules {
    /// The schedules of the organization with the shifts of all its posted rosters: the whole
    /// organization, for the reports.
    pub fn load(ctx: &dyn module_sdk_ledger::PostingReads, org: &Id) -> Result<Self> {
        let shifts = posted_shifts(ctx, org)?;
        Self::with_shifts(ctx, org, shifts)
    }

    /// The schedules of the organization with the shifts of the employees `employees` only (by
    /// the index of the parties): the forms and the calculations of these employees.
    pub fn load_of(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: &Id,
        employees: &[Id],
    ) -> Result<Self> {
        let shifts = posted_shifts_of(ctx, org, employees)?;
        Self::with_shifts(ctx, org, shifts)
    }

    fn with_shifts(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: &Id,
        shifts: HashMap<(Id, NaiveDate), Shift>,
    ) -> Result<Self> {
        let default = Schedule::org_default(ctx, org)?;
        let mut by_id = HashMap::new();
        if ctx.app().catalog_meta(WORK_SCHEDULE).is_some() {
            for item in ctx.catalog_items_page(WORK_SCHEDULE, Some(org))? {
                by_id.insert(item.id, Schedule::from_item(ctx, &item)?);
            }
        }
        let rostered = shifts.keys().map(|(e, d)| (*e, Period::of(*d))).collect();
        Ok(Schedules {
            default,
            by_id,
            shifts,
            rostered,
            week_normal: norms::WEEK_HOURS_NORMAL.versions(ctx)?,
        })
    }

    /// The normal weekly working time on `d` (`hr.week_hours_normal`); if no version is in force,
    /// returns the error that the norm is not set.
    pub fn week_normal(&self, d: NaiveDate) -> Result<Hours> {
        let code = norms::WEEK_HOURS_NORMAL.code();
        let v = module_sdk_ledger::norms::in_force_on(&self.week_normal, d).ok_or_else(|| {
            Error::business(format!(
                "Норму «{code}» на {} не задано",
                module_sdk_ledger::kernel::format_date_ua(d)
            ))
        })?;
        v.value.trim().parse().map(Hours::new).map_err(|_| {
            Error::internal(format!(
                "норма «{code}» має нечислове значення «{}»",
                v.value
            ))
        })
    }

    /// The hours of a day by the norm basis `calendar40` on `d`: the day of the five-day week of
    /// the normal working time (`hr.week_hours_normal`) scaled by `weekly / normal`.
    pub fn calendar40_day_hours(&self, weekly: Hours, d: NaiveDate) -> Result<Hours> {
        let normal = self.week_normal(d)?;
        Ok(Hours::new(
            five_day_hours(normal).value() * weekly.value() / normal.value(),
        ))
    }

    /// Norm hours of `from..=to` on the norm basis `calendar40`: the production calendar of a
    /// five-day week with the normal working time on `from`, scaled by `weekly / normal` (методика
    /// Мінекономіки, unverified).
    pub fn calendar40_hours(
        &self,
        cal: &Calendar,
        weekly: Decimal,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Decimal> {
        let normal = self.week_normal(from)?;
        let five = Schedule::five_day(normal);
        Ok(
            (five.norm(cal, from, to, Decimal::ONE).hours.value() * weekly / normal.value())
                .round_dp_with_strategy(2, ROUNDING),
        )
    }

    pub fn default_schedule(&self) -> &Schedule {
        &self.default
    }

    /// A schedule by id (the organization's default if `None` or unknown).
    pub fn get(&self, id: Option<Id>) -> &Schedule {
        // saturate: an employee without a schedule of their own works by the default one
        id.and_then(|i| self.by_id.get(&i)).unwrap_or(&self.default)
    }

    /// The schedule of an employee on a date.
    pub fn of(&self, emp: &Employee, tl: &Timeline, d: NaiveDate) -> &Schedule {
        let id = tl
            .terms_on(d)
            .map(OnDate::into_value)
            .and_then(|t| t.schedule)
            .or(emp.work_schedule);
        self.get(id)
    }

    /// Whether the employee works the default five-day 40-hour week on every day of the range (then
    /// the calculation by working days of the production calendar applies unchanged).
    pub fn is_default_five_day(
        &self,
        emp: &Employee,
        tl: &Timeline,
        from: NaiveDate,
        to: NaiveDate,
    ) -> bool {
        days(from, to).all(|d| {
            let s = self.of(emp, tl, d);
            // A day of the normal week (with no norm on the date it is not the default week).
            s.kind == ScheduleKind::FiveDay
                && self
                    .week_normal(d)
                    .is_ok_and(|w| s.day_hours == Hours::new(five_day_hours(w).value()))
        })
    }

    /// The days of `from..=to` paid at the average earnings. Порядок № 100, п. 8 абз. 1 (ред.
    /// постанови № 1398 від 30.07.1999) multiplies the daily average by «число робочих днів/годин …
    /// які мають бути оплачені за середнім заробітком», that is, the days the employee would have
    /// worked: the working days (shifts) of their schedule (ст. 58 КЗпП: the shift schedule is
    /// their schedule of work). On the five-day 40-hour week these are the working days of the
    /// production calendar (for a business trip too).
    pub fn pay_days(
        &self,
        cal: &Calendar,
        emp: &Employee,
        tl: &Timeline,
        from: NaiveDate,
        to: NaiveDate,
    ) -> u32 {
        if self.is_default_five_day(emp, tl, from, to) {
            return cal.working_days(from, to);
        }
        days(from, to)
            .filter(|d| self.day(cal, emp, tl, *d).is_working())
            .day_count()
    }

    /// The plan of a day for the full rate: the schedule day, or the shift of the posted roster for
    /// a roster schedule and for a month that a posted roster plans for the employee. A roster that
    /// moves the shifts of a cycle schedule is the plan of the timesheet, because under ст. 58 КЗпП
    /// the shift roster is the employee's work schedule.
    pub fn day(&self, cal: &Calendar, emp: &Employee, tl: &Timeline, d: NaiveDate) -> DayPlan {
        let s = self.of(emp, tl, d);
        if s.kind == ScheduleKind::Roster || self.rostered.contains(&(emp.id, Period::of(d))) {
            return self
                .shifts
                .get(&(emp.id, d))
                .map(|sh| DayPlan {
                    hours: sh.hours,
                    night: sh.night,
                    evening: sh.evening,
                })
                // saturate: a day without a shift in the roster is a day off
                .unwrap_or_default();
        }
        s.day(cal, d)
    }

    /// A posted roster shift of the employee on the date.
    pub fn shift(&self, emp: &Id, d: NaiveDate) -> Option<&Shift> {
        self.shifts.get(&(*emp, d))
    }

    /// The working-time norm of the employment days in `from..=to`: the number of days with hours,
    /// and `Σ hours × rate` by the terms of each day.
    pub fn norm(
        &self,
        cal: &Calendar,
        emp: &Employee,
        tl: &Timeline,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Norm {
        let mut out = Norm::default();
        for d in days(from, to) {
            let Some(terms) = tl.terms_on(d).map(OnDate::into_value) else {
                continue;
            };
            let p = self.day(cal, emp, tl, d);
            if p.is_working() {
                out.days += 1;
                out.hours += Hours::new(p.hours.value() * terms.rate.value());
            }
        }
        out.hours = Hours::new(out.hours.value().round_dp_with_strategy(2, ROUNDING));
        out
    }

    /// Norm hours of month `p` at the full rate, by the schedule in force on `d`: the base of the
    /// hourly rate `salary × rate / normHours`. For `5x40` they are working days × 8.
    pub fn month_hours(
        &self,
        cal: &Calendar,
        emp: &Employee,
        tl: &Timeline,
        p: Period,
        d: NaiveDate,
    ) -> Result<Decimal> {
        let s = self.of(emp, tl, d);
        Ok(match (s.kind, s.norm_basis) {
            (ScheduleKind::FiveDay | ScheduleKind::SixDay, _) => s.month_hours(cal, p),
            (_, NormBasis::Calendar40) => {
                self.calendar40_hours(cal, s.weekly_hours.value(), p.first_day(), p.last_day())?
            }
            (ScheduleKind::Cycle, NormBasis::Schedule) => s.month_hours(cal, p),
            (ScheduleKind::Roster, NormBasis::Schedule) => days(p.first_day(), p.last_day())
                .filter_map(|d| self.shifts.get(&(emp.id, d)))
                .map(|sh| sh.hours.value())
                .sum(),
        })
    }
}

impl Schedules {
    /// Norm hours of the months `first..=last` at the full rate, by the schedule in force on `at`:
    /// what an hourly tariff is turned into a monthly pay by. A month that a roster does not plan
    /// (the months before the employment have none) takes the norm of the five-day week of the same
    /// weekly hours.
    pub fn norm_hours(
        &self,
        cal: &Calendar,
        (emp, tl): (&Employee, &Timeline),
        (first, last): (Period, Period),
        at: NaiveDate,
    ) -> Result<Hours> {
        let mut out = Decimal::ZERO;
        for p in first.through(last) {
            let planned = self.month_hours(cal, emp, tl, p, at)?;
            out += if planned.is_zero() {
                let weekly = self.of(emp, tl, at).weekly_hours.value();
                self.calendar40_hours(cal, weekly, p.first_day(), p.last_day())?
            } else {
                planned
            };
        }
        Ok(Hours::new(out))
    }
}

/// The day of a five-day week of `weekly` hours: a fifth of the week, to the hundredth.
pub fn five_day_hours(weekly: Hours) -> Hours {
    // not-a-norm: technical: five working days of a five-day week and five full days of a six-day week (ст. 52 КЗпП names the week, not the number): the definition of the kind of a schedule
    Hours::new((weekly.value() / dec!(5)).round_dp_with_strategy(2, ROUNDING))
}

/// Catalog type `hr.work_schedule`.
pub struct WorkScheduleCatalog;

impl CatalogType for WorkScheduleCatalog {
    fn meta(&self) -> CatalogTypeMeta {
        CatalogTypeMeta::of(WORK_SCHEDULE, "Графік роботи", "Графіки роботи")
            .search_by(&["code", "name"])
            .org_scoped()
            .data_of::<WorkScheduleData>()
            .table(TableMeta::new(CYCLE, "Цикл змін", CycleRow::field_metas()))
    }

    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        item: &CatalogItem,
        phase: Phase,
        out: &mut CardChecks,
    ) -> Result<()> {
        if phase != Phase::Withdraw && !item.is_group {
            out.notices(salary_week_notice(ctx, item)?);
        }
        Ok(())
    }
}

/// The warning of a longer schedule that does not say what week the salaries are set for.
fn salary_week_notice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    item: &CatalogItem,
) -> Result<Option<Notice>> {
    let f = WorkScheduleData::F;
    let d = WorkScheduleData::read_draft(&item.data).strict()?;
    // now: a card has no date, so its week is compared with the norm in force today.
    let normal = norms::WEEK_HOURS_NORMAL.on(ctx, ctx.app().today())?;
    if d.critical_infrastructure != Some(true)
        || d.weekly_hours.is_none_or(|weekly| weekly <= normal)
        || d.salary_week.is_some()
        || d.salary_covers_week == Some(true)
    {
        return Ok(None);
    }
    Ok(Some(Notice::on(
        HrCardNotice::ScheduleSalaryWeekNotStated,
        FieldError::new(
            data_key(f.salary_week.name()),
            format!(
                "Тиждень графіка довший за {} год: вкажіть, за яку тривалість тижня встановлено оклади його працівників. Якщо за звичайний тиждень, програма збільшить їх пропорційно нормі (ч. 7 ст. 6 Закону № 2136-IX)",
                normal.value().normalize()
            ),
        ),
    )))
}

/// Seeder `payroll.work_schedules_default`: creates `5x40` and `6x40` for every organization that
/// has employees. It assigns no schedule to employees, because an empty field means the default.
pub fn seed_defaults(ctx: &mut WriteCtx<'_>) -> Result<()> {
    let orgs: Vec<Id> = ctx
        .catalog_items(
            <module_sdk_ledger::kinds::Organization as module_sdk_ledger::typed::Kind>::CODE,
            None,
        )?
        .into_iter()
        .map(|o| o.id)
        .collect();
    for org in orgs {
        if ctx
            .catalog_items(crate::hr::model::catalogs::employee::EMPLOYEE, Some(&org))?
            .is_empty()
        {
            continue;
        }
        ensure_defaults(ctx, &org)?;
    }
    Ok(())
}

/// The organization key in the data of a new card (`create_catalog_item`).
const ORG_KEY: &str = "org";

/// Creates `5x40` and `6x40` of an organization when missing.
pub fn ensure_defaults(ctx: &mut WriteCtx<'_>, org: &Id) -> Result<()> {
    let have: Vec<String> = ctx
        .catalog_items(WORK_SCHEDULE, Some(org))?
        .into_iter()
        .map(|i| i.code)
        .collect();
    let f = WorkScheduleData::F;

    // The standard cards are computed from the norms in force on the seeding day. The week comes
    // from ч. 1 ст. 50 КЗпП. A day of a five-day week is a fifth of the week (ч. 1 ст. 52 names no
    // number: the rules of the enterprise do). A day of a six-day week comes from ч. 2 ст. 52, and
    // the day before the day off in a six-day week from ч. 2 ст. 53.
    use crate::hr::model::norms::keys::{
        SIX_DAY_WEEK_DAY_HOURS_MAX, SIX_DAY_WEEK_PRE_REST_DAY_HOURS_MAX, WEEK_HOURS_NORMAL,
    };
    let today = ctx.app().today();
    let week = WEEK_HOURS_NORMAL.on(ctx, today)?;
    let five_day = Hours::new(five_day_hours(week).value().normalize());
    let six_day = SIX_DAY_WEEK_DAY_HOURS_MAX.on(ctx, today)?;
    let saturday = SIX_DAY_WEEK_PRE_REST_DAY_HOURS_MAX.on(ctx, today)?;
    let text = |h: Hours| json!(h.value().normalize().to_string());

    // The input of a new card names its organization by `org`, then the fields of the card.
    let (org_key, org) = (ORG_KEY, json!(org));
    if !have.iter().any(|c| c == FIVE_DAY_CODE) {
        ctx.create_catalog_item(
            WORK_SCHEDULE,
            FIVE_DAY_CODE,
            &format!("П'ятиденка {} год", week.value().normalize()),
            crate::hr::model::stored(&[
                (org_key, org.clone()),
                (f.kind.name(), json!(ScheduleKind::FiveDay.code())),
                (f.weekly_hours.name(), text(week)),
                (f.day_hours.name(), text(five_day)),
            ]),
        )?;
    }
    if !have.iter().any(|c| c == SIX_DAY_CODE) {
        ctx.create_catalog_item(
            WORK_SCHEDULE,
            SIX_DAY_CODE,
            &format!("Шестиденка {} год", week.value().normalize()),
            crate::hr::model::stored(&[
                (org_key, org),
                (f.kind.name(), json!(ScheduleKind::SixDay.code())),
                (f.weekly_hours.name(), text(week)),
                (f.day_hours.name(), text(six_day)),
                (f.saturday_hours.name(), text(saturday)),
            ]),
        )?;
    }

    Ok(())
}

/// The invariants of a work schedule (`module_sdk_ledger::typed::CatalogInvariants`): the hours a
/// week (ст. 50 КЗпП, ст. 6 Закону № 2136-IX), the six-day week (ст. 52 КЗпП) and the cycle of a
/// shift schedule. A malformed number of hours or cycle start rejects the card with an error on
/// that field; the errors are returned together.
impl CatalogInvariants for WorkSchedule {
    type Reading = CardDraft<WorkSchedule>;

    fn check(
        card: &Self::Reading,
        ctx: &dyn PostingReads,
        _errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let (d, f) = (&card.data, WorkScheduleData::F);
        let mut errors = Vec::new();
        // saturate: the default kind of a schedule is a five-day week
        let kind = d.kind.unwrap_or(ScheduleKind::FiveDay);
        card.strict_fields(&[f.weekly_hours.erased()])?;
        // ч. 1 ст. 50 КЗпП: the week may not exceed the normal working time
        // (`hr.week_hours_normal`, 40 hours). ч. 1 ст. 6 Закону № 2136-IX: under martial law it may
        // be up to `hr.martial_week_hours_max` (60) for the group of workers
        // `hr.martial_week_hours_scope` (from 19.07.2022, workers at critical infrastructure
        // objects, which the schedule has a flag for). The check uses the working date; the
        // timesheet warns for months outside martial law.
        let today = ctx.app().today();
        let normal = norms::WEEK_HOURS_NORMAL.on(ctx, today)?;
        // saturate: a card without the hours of a week has the normal working time
        let weekly = d.weekly_hours.unwrap_or(normal);
        errors.extend(weekly_error(ctx, d, weekly, normal, today)?);
        if kind == ScheduleKind::SixDay {
            card.strict_fields(&[f.day_hours.erased()])?;
            card.strict_fields(&[f.saturday_hours.erased()])?;
            errors.extend(six_day_error(ctx, d, weekly, today)?);
        }
        if kind == ScheduleKind::Cycle {
            card.strict_fields(&[f.cycle_start.erased()])?;
            cycle_errors(d, &card.item, &mut errors)?;
        }
        Error::check(errors)
    }
}

/// The path of a field of the card in an error.
fn data_key(field: &str) -> String {
    format!("data.{field}")
}

/// The week must be above zero and within the normal working time, or within the longer one that
/// martial law allows on the date.
fn weekly_error(
    ctx: &dyn PostingReads,
    d: &WorkScheduleDataDraft,
    weekly: Hours,
    normal: Hours,
    today: NaiveDate,
) -> Result<Option<FieldError>> {
    let error = |text: String| {
        Some(FieldError::new(
            data_key(WorkScheduleData::F.weekly_hours.name()),
            text,
        ))
    };
    if !weekly.is_positive() {
        return Ok(error("Годин на тиждень — більше 0".to_string()));
    }

    // The longer week and whether it covers this schedule. Before 24.03.2022 neither norm is in
    // force, so nobody has a longer week (Закон № 2136-IX).
    let martial = Calendar::load(ctx)?.is_martial(today);
    let increased = match (
        norms::MARTIAL_WEEK_HOURS_MAX.on(ctx, today)?,
        norms::MARTIAL_WEEK_HOURS_SCOPE.on(ctx, today)?,
    ) {
        (Some(max), Some(scope)) if martial => {
            let all = match scope {
                norms::MartialWeekHoursScope::All => true,
                norms::MartialWeekHoursScope::CriticalInfrastructure => false,
            };
            Some((max, all))
        }
        (Some(_) | None, _) => None,
    };
    let critical = d.critical_infrastructure == Some(true);
    if weekly <= normal || increased.is_some_and(|(max, all)| (all || critical) && weekly <= max) {
        return Ok(None);
    }
    let n = normal.value().normalize();
    let msg = match (increased, critical) {
        (Some((max, true)), _) => format!(
            "Годин на тиждень — не більше {} під час воєнного стану (ч. 1 ст. 6 Закону № 2136-IX)",
            max.value().normalize()
        ),
        (Some((max, false)), true) => format!(
            "Годин на тиждень — не більше {} для працівників об'єктів критичної інфраструктури під час воєнного стану (ч. 1 ст. 6 Закону № 2136-IX)",
            max.value().normalize()
        ),
        (None, true) => format!(
            "Годин на тиждень — не більше {n} (ч. 1 ст. 50 КЗпП): збільшення до 60 годин для об'єктів критичної інфраструктури діє лише в період воєнного стану (ч. 1 ст. 6 Закону № 2136-IX)"
        ),
        (Some((_, false)) | None, false) => format!(
            "Годин на тиждень — не більше {n} (ч. 1 ст. 50 КЗпП); до 60 — лише під час воєнного стану для працівників об'єктів критичної інфраструктури: позначте «Об'єкт критичної інфраструктури» (ч. 1 ст. 6 Закону № 2136-IX)"
        ),
    };

    Ok(error(msg))
}

/// Five full days and the day before the day off make the week (ст. 52 КЗпП).
fn six_day_error(
    ctx: &dyn PostingReads,
    d: &WorkScheduleDataDraft,
    weekly: Hours,
    today: NaiveDate,
) -> Result<Option<FieldError>> {
    let day = match d.day_hours {
        Some(h) => h.value(),
        None => norms::SIX_DAY_WEEK_DAY_HOURS_MAX.on(ctx, today)?.value(),
    };
    // not-a-norm: technical: a six-day week has five full days (ст. 52 КЗпП names the week, not the
    // number): the definition of the kind of a schedule
    let full_days = day * dec!(5);
    // The hours of Saturday that are not entered are the rest of the week.
    let Some(saturday) = d.saturday_hours.map(Hours::value) else {
        return Ok(None);
    };
    if full_days + saturday == weekly.value() {
        return Ok(None);
    }
    Ok(Some(FieldError::new(
        data_key(WorkScheduleData::F.saturday_hours.name()),
        format!(
            "Шестиденний тиждень: {} год × 5 днів + {} год суботи = {} год, а годин на тиждень — {} (ст. 52 КЗпП)",
            day.normalize(),
            saturday.normalize(),
            (full_days + saturday).normalize(),
            weekly.value().normalize()
        ),
    )))
}

/// A shift schedule has the start of its cycle and its days, each shift within a day.
fn cycle_errors(
    d: &WorkScheduleDataDraft,
    item: &CatalogItem,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    if d.cycle_start.is_none() {
        errors.push(FieldError::new(
            data_key(WorkScheduleData::F.cycle_start.name()),
            "Для змінного графіка вкажіть початок циклу",
        ));
    }

    // The cycle is a table of the card (`TableMeta`), not a field of the data.
    let rows = item.data.get(CYCLE).and_then(Value::as_array);
    if rows.is_none_or(|r| r.is_empty()) {
        errors.push(FieldError::new(
            data_key(CYCLE),
            "Для змінного графіка заповніть цикл змін: хоча б один день",
        ));
    }
    let c = CycleRow::F;
    for (i, r) in rows.into_iter().flatten().enumerate() {
        let Some(r) = r.as_object() else { continue };
        let hours = row_hours(r, c.hours)?;
        let night = row_hours(r, c.night_hours)?;
        let evening = row_hours(r, c.evening_hours)?;
        // A shift is within a day.
        // not-a-norm: technical: a day has 24 hours (the upper bound on the hours of a day)
        if hours < Hours::from_int(0) || hours > Hours::from_int(24) {
            errors.push(FieldError::new(
                format!("data.{CYCLE}[{i}].{}", c.hours.name()),
                format!("Цикл змін, рядок {}: годин — від 0 до 24", i + 1),
            ));
        }
        if night > hours || evening > hours {
            errors.push(FieldError::new(
                format!("data.{CYCLE}[{i}].{}", c.night_hours.name()),
                format!(
                    "Цикл змін, рядок {}: нічних і вечірніх годин не більше, ніж годин зміни",
                    i + 1
                ),
            ));
        }
    }

    Ok(())
}

/// Registers the catalog.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.catalog(WorkScheduleCatalog)
        .place("hr", 30)
        .typed::<WorkSchedule>()
        .invariants();
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    fn p(s: &str) -> Period {
        s.parse().unwrap()
    }

    #[test]
    fn five_day_november_2026_martial() {
        // 1.11.2026 is a Sunday: 21 working days × 8 = 168 hours.
        let cal = Calendar::martial();
        let s = Schedule::five_day(Hours::from_int(40));
        let n = s.norm(
            &cal,
            p("2026-11").first_day(),
            p("2026-11").last_day(),
            dec!(1),
        );
        assert_eq!((n.days, n.hours), (21, Hours::new(dec!(168))));
        assert_eq!(
            s.norm(&cal, d("2026-11-01"), d("2026-11-30"), dec!(0.5))
                .hours,
            Hours::new(dec!(84))
        );
    }

    #[test]
    fn six_day_october_2026() {
        // 1.10.2026 is a Thursday: 22 weekdays × 7 + 5 Saturdays × 5 = 179 hours, 27 days. 14
        // October (Defenders' Day) is a working day under martial law.
        let cal = Calendar::martial();
        let mut s = Schedule::five_day(Hours::from_int(40));
        s.kind = ScheduleKind::SixDay;
        s.day_hours = Hours::new(dec!(7));
        s.saturday_hours = Hours::new(dec!(5));
        let n = s.norm(&cal, d("2026-10-01"), d("2026-10-31"), dec!(1));
        assert_eq!((n.days, n.hours), (27, Hours::new(dec!(179))));
    }

    #[test]
    fn cycle_two_by_two() {
        // 2/2 by 12 hours from 01.11.2026: shifts on 1, 2, 5, 6, …, 29, 30 → 16 shifts, 192 hours
        let cal = Calendar::martial();
        let mut s = Schedule::five_day(Hours::from_int(40));
        s.kind = ScheduleKind::Cycle;
        s.cycle_start = Some(d("2026-11-01"));
        let shift = CycleDay {
            hours: Hours::new(dec!(12)),
            night: Hours::new(dec!(8)),
            evening: Hours::new(dec!(2)),
        };
        s.cycle = vec![shift, shift, CycleDay::default(), CycleDay::default()];
        let n = s.norm(&cal, d("2026-11-01"), d("2026-11-30"), dec!(1));
        assert_eq!((n.days, n.hours), (16, Hours::new(dec!(192))));
        assert!(s.day(&cal, d("2026-11-30")).is_working());
        assert!(!s.day(&cal, d("2026-11-28")).is_working());
        // Before the start the cycle runs backwards.
        assert!(!s.day(&cal, d("2026-10-31")).is_working());
        assert!(s.day(&cal, d("2026-10-29")).is_working());
    }

    #[test]
    fn pre_holiday_peacetime() {
        // peacetime: 31.12.2026 (Thursday) before 1 January is 7 hours (ст. 53 КЗпП)
        let cal = Calendar::peacetime();
        let s = Schedule::five_day(Hours::from_int(40));
        assert_eq!(s.day(&cal, d("2026-12-31")).hours, Hours::new(dec!(7)));
        assert_eq!(s.day(&cal, d("2026-12-30")).hours, Hours::new(dec!(8)));
        assert_eq!(
            Schedule::five_day(Hours::from_int(40))
                .day(&Calendar::martial(), d("2026-12-31"))
                .hours,
            Hours::new(dec!(8))
        );
    }

    #[test]
    fn accounting_periods() {
        let q = AccountingPeriod::Quarter;
        assert_eq!(
            q.months_of(p("2026-11")),
            vec![p("2026-10"), p("2026-11"), p("2026-12")]
        );
        assert!(q.is_last_month(p("2026-12")));
        assert!(!q.is_last_month(p("2026-11")));
        assert!(AccountingPeriod::Month.is_last_month(p("2026-11")));
    }
}
