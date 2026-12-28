//! `hr.costObjectHours.get {org, from, to, worked?}`: the hours of the employees by cost object and
//! direction of a period, from the posted «Облік часу за об'єктами витрат», and, on request, the
//! hours they worked by the posted timesheets П-5. It is the public reading of what the closing
//! reads through `module_sdk_ledger::ports::LaborHours`: an extension or an external system gets
//! the same hours.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::kernel::Hours;
use module_sdk_ledger::ports::{LaborDirection, LaborTarget};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::usecase::Access;
use serde::Serialize;

use crate::hr::documents::time_allocation::hours::{WorkedHours, total};
use crate::hr::documents::time_allocation::{TimeAllocation, day_of, posted_rows};

/// The longest period of one call, months.
const MAX_MONTHS: i32 = 36;

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct CostObjectHoursInput {
        org: ["required", "uuid"],
        from: ["required", "date"],
        to: ["required", "date"],
        worked: "boolean",
    }
}

/// The hours of an employee in a month on one cost object or direction (both blank: the hours
/// without an object).
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AllocatedHours {
    pub month: Period,
    pub employee: Id,
    #[serde(rename = "employee$")]
    pub employee_name: String,
    pub cost_object: Option<Id>,
    #[serde(rename = "costObject$")]
    pub cost_object_name: Option<String>,
    /// The code of the direction (`IDLE`, `SALES`, …).
    pub direction: Option<String>,
    #[serde(rename = "direction$")]
    pub direction_label: Option<String>,
    pub hours: Qty,
}

/// The hours an employee worked in a month by the timesheet.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TimesheetHours {
    pub month: Period,
    pub employee: Id,
    #[serde(rename = "employee$")]
    pub employee_name: String,
    pub hours: Qty,
}

#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
pub struct CostObjectHours {
    pub rows: Vec<AllocatedHours>,
    /// Only with `worked: true`. An employee without a posted timesheet has no row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worked: Option<Vec<TimesheetHours>>,
}

/// What the hours of a month are summed by, in the order of the rows: of an employee the hours
/// without an object and a direction come first, then those of the directions, then of the objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Spent {
    employee: Id,
    cost_object: Option<Id>,
    direction: Option<LaborDirection>,
}

pub struct CostObjectHoursGet;

impl Query for CostObjectHoursGet {
    const NAME: &'static str = "hr.costObjectHours.get";
    /// The hours are those of the documents «Облік часу за об'єктами витрат».
    const ACCESS: Access = Access::doc::<TimeAllocation>(DocAction::Read);
    const DESCRIPTION: &'static str =
        "Години працівників за об'єктами витрат і напрямами за період, на вимогу — і за табелем";
    const DETAILS: &'static str = "Години з проведених документів «Облік часу за об'єктами витрат» за днями періоду, згорнуті за місяцем, працівником і об'єктом витрат або напрямом; рядок без дня належить останньому дню місяця. worked: true додає відпрацьовані години з проведених табелів. Період — до 36 місяців.";
    const LABELS: &'static [(&'static str, &'static str)] =
        &[("worked", "Додати відпрацьовані години за табелем")];
    type Speed = SlowOnLargeData;
    type Input = CostObjectHoursInput;
    type Output = CostObjectHours;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(&self, input: CostObjectHoursInput, ctx: &ReadCtx<'_>) -> Result<CostObjectHours> {
        let (from, to) = (*input.from, *input.to);
        if to < from {
            return Err(Error::field("to", "Кінець періоду раніший за початок"));
        }
        let (first, last) = (Period::of(from), Period::of(to));
        if first.months_until(last) >= MAX_MONTHS {
            return Err(Error::field(
                "to",
                format!("Період довший за {MAX_MONTHS} місяців: звузьте його"),
            ));
        }

        let days = from..=to;
        let mut names = Names::default();
        let mut worked = (input.worked == Some(true)).then(Vec::new);
        let mut rows = Vec::new();
        for month in first.through(last) {
            let mut sums: BTreeMap<Spent, Hours> = BTreeMap::new();
            for r in posted_rows(ctx, Ref::new(*input.org), month)? {
                if !days.contains(&day_of(r.day, month)) {
                    continue;
                }
                let (cost_object, direction) = match r.target {
                    LaborTarget::CostObject(o) => (Some(o.id()), None),
                    LaborTarget::Direction { direction, .. } => (None, Some(direction)),
                    LaborTarget::Unallocated => (None, None),
                };
                let of = Spent {
                    employee: r.employee.id(),
                    cost_object,
                    direction,
                };
                *sums.entry(of).or_insert(Hours::ZERO) += r.hours;
            }

            for (of, hours) in sums {
                let Spent {
                    employee,
                    cost_object,
                    direction,
                } = of;
                rows.push(AllocatedHours {
                    month,
                    employee,
                    employee_name: names.of(ctx, employee)?,
                    cost_object,
                    cost_object_name: cost_object.map(|o| names.of(ctx, o)).transpose()?,
                    direction: direction.map(|d| d.code().to_string()),
                    direction_label: direction.map(|d| d.label().to_string()),
                    hours: Qty::new(hours.value()),
                });
            }
            if let Some(worked) = &mut worked {
                worked.extend(timesheet(ctx, &input.org, month, &days, &mut names)?);
            }
        }
        Ok(CostObjectHours { rows, worked })
    }
}

/// The hours of the days of `month` within `days` by the posted timesheets.
fn timesheet(
    ctx: &ReadCtx<'_>,
    org: &Id,
    month: Period,
    days: &std::ops::RangeInclusive<NaiveDate>,
    names: &mut Names,
) -> Result<Vec<TimesheetHours>> {
    let all = WorkedHours::load(ctx, org, month)?;
    let mut out = Vec::new();
    for (employee, _) in all.by_employee() {
        let Some(by_day) = all.of(&employee) else {
            continue;
        };
        let within = by_day
            .iter()
            .filter(|(day, _)| days.contains(day))
            .map(|(day, hours)| (*day, *hours))
            .collect();
        out.push(TimesheetHours {
            month,
            employee,
            employee_name: names.of(ctx, employee)?,
            hours: Qty::new(total(&within).value()),
        });
    }
    Ok(out)
}

/// The names of the employees and the cost objects, each read once.
#[derive(Default)]
struct Names(BTreeMap<Id, String>);

impl Names {
    fn of(&mut self, ctx: &ReadCtx<'_>, id: Id) -> Result<String> {
        if let Some(name) = self.0.get(&id) {
            return Ok(name.clone());
        }
        let name = ctx.repr(&id.to_string())?;
        self.0.insert(id, name.clone());
        Ok(name)
    }
}
