//! The days of the timesheet worked in part: the hours of the day are less than the norm of the
//! employee's day.
//!
//! The wage is for the work done (КЗпП ст. 94; Закон «Про оплату праці» ст. 1), so such a day enters
//! the salary, the working time of the minimum wage (ст. 3-1: «пропорційно до виконаної норми
//! праці») and the allowances by its part: hours / the norm of the day. The norm is the schedule's
//! day times the work rate of the terms. The row keeps the whole number of the days with hours; the
//! part not worked stands apart ([`crate::payroll::calc::AccrualRow::short_days`]).
//!
//! An hourly wage counts the hours themselves, and under the summarized recording of the working
//! time (ст. 61 КЗпП) the norm is of the period, not of the day; a shift of a roster may be written
//! on two days. The rule does not touch them.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::kernel::trace::{Calc, Source, Unit, Val};
use module_sdk_ledger::kernel::{Days, Exact, FractionalDays, Hours, ROUNDING};
use module_sdk_ledger::prelude::*;

use crate::hr::{Employee, ScheduleKind, Timeline};
use crate::payroll::calc::Env;
use crate::payroll::calc::late_idle::salary_hours;
use crate::print::common::terms_on;

/// The parts of the days not worked, by date.
#[derive(Debug, Default)]
pub(crate) struct ShortDays(BTreeMap<NaiveDate, Exact>);

impl ShortDays {
    /// The days of month `p` worked in part by the posted timesheet; none without a timesheet and
    /// in a month paid by whole days ([`Env::is_paid_by_whole_days`]).
    pub(crate) fn of(env: &Env<'_>, emp: &Employee, tl: &Timeline, p: Period) -> Result<Self> {
        if env.is_paid_by_whole_days(p) {
            return Ok(Self::default());
        }
        let Some(sheet) = salary_hours(env, emp, tl, p)? else {
            return Ok(Self::default());
        };
        let schedules = env.schedules(&emp.id)?;
        let mut out = BTreeMap::new();
        for (d, hours) in sheet.worked_by_date {
            let schedule = schedules.of(emp, tl, d);
            if schedule.summarized
                || schedule.kind == ScheduleKind::Roster
                || tl.dims_on(emp, d).into_value().pay_basis.is_hourly()
            {
                continue;
            }
            let plan = schedules.day(&env.cal, emp, tl, d);
            let rate = terms_on(tl, emp, d).rate.value();
            let norm = Hours::new((plan.hours.value() * rate).round_dp_with_strategy(2, ROUNDING));
            let hours = Hours::new(hours);
            if !plan.is_working() || !hours.is_positive() || hours >= norm {
                continue;
            }
            if let Some(part) = (norm - hours).ratio(norm) {
                out.insert(d, part);
            }
        }
        Ok(ShortDays(out))
    }

    /// The part not worked of the days `from..=to`, in days.
    pub(super) fn between(&self, from: NaiveDate, to: NaiveDate) -> FractionalDays {
        let sum: Exact = self.0.range(from..=to).map(|(_, part)| *part).sum();
        FractionalDays::new(sum.decimal().round_dp_with_strategy(DAY_PLACES, ROUNDING)).normalized()
    }
}

// not-a-norm: technical: the places of a part of a day kept in the row (a kopeck of a salary of a
// million is not lost)
const DAY_PLACES: u32 = 8;

/// The time worked of a salary row: the days with hours and, of them, the part not worked.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Worked {
    pub days: u32,
    /// Zero without days worked in part.
    pub short: FractionalDays,
}

impl Worked {
    /// The days worked, each day worked in part by its part.
    pub(crate) fn time(self) -> FractionalDays {
        (FractionalDays::from(Days::new(i64::from(self.days))) - self.short).positive_part()
    }

    /// «21,5», «22»: the parts of days to the hundredth.
    pub(super) fn text(self) -> String {
        let shown = self.time().decimal().round_dp_with_strategy(2, ROUNDING);
        shown.normalize().to_string().replace('.', ",")
    }

    /// The part not worked as the row keeps it.
    pub(super) fn short_days(self) -> Option<FractionalDays> {
        (!self.short.is_zero()).then_some(self.short)
    }

    /// The days of the calculation: `days` less the part not worked.
    pub(super) fn time_t(self, c: &mut Calc, days: Val, source: impl FnOnce() -> Source) -> Val {
        time_t(c, days, self.short_days(), source)
    }
}

/// `days` less the part `short` of the days worked in part.
pub(crate) fn time_t(
    c: &mut Calc,
    days: Val,
    short: Option<FractionalDays>,
    source: impl FnOnce() -> Source,
) -> Val {
    let Some(short) = short.filter(|s| !s.is_zero()) else {
        return days;
    };
    let short = c.operand("shortDays", short.decimal(), Unit::Days, source);
    c.sub(&days, &short)
}
