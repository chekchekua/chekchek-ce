//! The allocation of the direct labour costs by hours (НП(С)БО 16 п. 11, 13, 14), for every employee
//! apart: a cost of the employee × the hours of the target ÷ the hours of the employee. The costs of
//! the hours that name neither a cost object nor a direction stay where they are.

use std::collections::BTreeMap;

use module_sdk_ledger::gl::{CarriedSide, allocate_table_regulated};
use module_sdk_ledger::kernel::{Exact, Hours};
use module_sdk_ledger::kinds::Employee;
use module_sdk_ledger::ports::{LaborCost, LaborHoursRow, LaborTarget};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

/// A part of the costs of a side of 23 that goes to a target.
#[derive(Debug, Clone, PartialEq)]
pub struct Allocated {
    pub side: CarriedSide,
    pub target: LaborTarget,
    pub hours: Hours,
    pub amount: Amount,
}

/// What the hours of the month give.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LaborAllocation {
    /// By side and target, the employees added up: no entry shows the wages of one person.
    pub parts: Vec<Allocated>,
    /// The employees with more hours allocated than worked: `(employee, allocated, worked)`.
    pub over: Vec<(Ref<Employee>, Hours, Hours)>,
    /// The costs of the employees without hours of allocation.
    pub without_hours: Amount,
}

/// The hours the costs of an employee are divided by: the greater of the hours of the timesheet and
/// of the time documents (a provisional decision). Fewer hours in the documents leave a
/// part without an object; more hours never allocate more than the costs.
fn denominator(worked: Hours, allocated: Hours) -> Hours {
    worked.max(allocated)
}

/// Allocates `costs` by `rows`; `worked` are the hours of the timesheets (a contractor has none).
pub fn allocate(
    rows: &[LaborHoursRow],
    worked: &BTreeMap<Ref<Employee>, Hours>,
    costs: &[LaborCost],
) -> Result<LaborAllocation> {
    let mut out = LaborAllocation::default();
    let mut by_employee: BTreeMap<Ref<Employee>, Vec<&LaborCost>> = BTreeMap::new();
    for c in costs {
        by_employee.entry(c.employee).or_default().push(c);
    }

    for (employee, costs) in by_employee {
        let hours: Vec<&LaborHoursRow> = rows.iter().filter(|r| r.employee == employee).collect();
        let targets = targets_of(&hours);
        let entered: Hours = hours.iter().map(|r| r.hours).sum();
        let in_timesheet = match worked.get(&employee) {
            Some(hours) => *hours,
            None => Hours::ZERO,
        };
        if entered > in_timesheet && in_timesheet.is_positive() {
            out.over.push((employee, entered, in_timesheet));
        }
        if targets.is_empty() {
            if hours.is_empty() {
                out.without_hours += costs.iter().map(|c| c.amount).sum::<Amount>();
            }
            continue;
        }

        let all = denominator(in_timesheet, entered);
        let named: Hours = targets.iter().map(|(_, h)| *h).sum();
        let weights: Vec<Exact> = targets
            .iter()
            .map(|(_, h)| *h)
            .chain(std::iter::once(all - named))
            .map(|h| Exact::new(h.value()))
            .collect();
        let of: Vec<LaborTarget> = targets.into_iter().map(|(t, _)| t).collect();
        for (side, target, amount) in split(&costs, &of, &weights)? {
            add(&mut out.parts, side, target, amount);
        }
    }

    for part in &mut out.parts {
        part.hours = rows
            .iter()
            .filter(|r| r.target == part.target)
            .map(|r| r.hours)
            .sum();
    }
    Ok(out)
}

/// The hours of an employee by target, in the order of the rows, without the unallocated ones.
fn targets_of(rows: &[&LaborHoursRow]) -> Vec<(LaborTarget, Hours)> {
    let mut out: Vec<(LaborTarget, Hours)> = Vec::new();
    for r in rows {
        if r.target == LaborTarget::Unallocated || !r.hours.is_positive() {
            continue;
        }
        match out.iter_mut().find(|(t, _)| *t == r.target) {
            Some((_, h)) => *h += r.hours,
            None => out.push((r.target.clone(), r.hours)),
        }
    }
    out
}

/// `total` in proportion to `weights`, to the kopeck ([`Amount::allocate`]).
pub fn share_by(total: Amount, weights: &[Exact]) -> Result<Vec<Amount>> {
    let weights: Vec<_> = weights.iter().map(|w| w.decimal()).collect();
    Amount::allocate(total, &weights).map_err(|e| Error::internal(e.to_string()))
}

/// The costs of one employee split between the targets. The last weight is that of the hours or the
/// pay without a target. П1: a regulated row of 23 (item × division) is split between the targets first,
/// and its sets after.
pub fn split<T: Clone>(
    costs: &[&LaborCost],
    targets: &[T],
    weights: &[Exact],
) -> Result<Vec<(CarriedSide, T, Amount)>> {
    let mut groups: BTreeMap<CarriedSide, Vec<&LaborCost>> = BTreeMap::new();
    for c in costs {
        groups.entry(c.side.regulated()).or_default().push(c);
    }
    let mut out = Vec::new();
    for (regulated, rows) in groups {
        let total: Amount = rows.iter().map(|c| c.amount).sum();
        let shares = share_by(total, weights)?;
        let cells = match rows.as_slice() {
            [_] => shares.iter().map(|s| vec![*s]).collect(),
            _ => {
                let nets: Vec<(CarriedSide, Amount)> =
                    rows.iter().map(|c| (regulated.clone(), c.amount)).collect();
                allocate_table_regulated(&shares, &nets)?
            }
        };
        for (target, by_row) in targets.iter().zip(cells) {
            for (row, part) in rows.iter().zip(by_row) {
                if !part.is_zero() {
                    out.push((row.side.clone(), target.clone(), part));
                }
            }
        }
    }
    Ok(out)
}

fn add(parts: &mut Vec<Allocated>, side: CarriedSide, target: LaborTarget, amount: Amount) {
    match parts
        .iter_mut()
        .find(|p| p.side == side && p.target == target)
    {
        Some(p) => p.amount += amount,
        None => parts.push(Allocated {
            side,
            target,
            hours: Hours::ZERO,
            amount,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use module_sdk_ledger::ports::LaborDirection;
    use rust_decimal_macros::dec;

    fn target(direction: LaborDirection) -> LaborTarget {
        LaborTarget::Direction {
            direction,
            analytics: Default::default(),
        }
    }

    fn one(document: [i64; 2], worked: i64) -> LaborAllocation {
        let employee = Ref::new(Id::new());
        let row = |direction, hours| LaborHoursRow {
            employee,
            target: target(direction),
            hours: Hours::from_int(hours),
            day: None,
        };
        let costs = [LaborCost {
            employee,
            side: CarriedSide::plain(Default::default()),
            amount: Amount::new(dec!(46902.34)),
        }];
        let rows = [
            row(LaborDirection::Sales, document[0]),
            row(LaborDirection::Training, document[1]),
        ];
        let worked = [(employee, Hours::from_int(worked))].into_iter().collect();
        allocate(&rows, &worked, &costs).unwrap()
    }

    fn amounts(a: &LaborAllocation) -> Vec<Amount> {
        a.parts.iter().map(|p| p.amount).collect()
    }

    /// 46 902,34 × 120/180 = 31 268,2267; × 60/180 = 15 634,1133: over the timesheet the hours of
    /// the documents are the whole.
    #[test]
    fn more_hours_than_worked_never_allocate_more_than_the_costs() {
        let a = one([120, 60], 160);
        assert_eq!(
            amounts(&a),
            [Amount::new(dec!(31268.23)), Amount::new(dec!(15634.11))]
        );
        assert_eq!(a.over.len(), 1);
    }

    /// 46 902,34 × 100/160 = 29 313,9625; × 40/160 = 11 725,585; × 20/160 = 5 862,7925 stay without
    /// a target; the kopeck goes to the largest remainder (…,585).
    #[test]
    fn fewer_hours_leave_a_part_in_the_pool() {
        let a = one([100, 40], 160);
        assert_eq!(
            amounts(&a),
            [Amount::new(dec!(29313.96)), Amount::new(dec!(11725.59))]
        );
        assert!(a.over.is_empty());
    }

    #[test]
    fn an_employee_without_hours_keeps_the_costs_in_the_pool() {
        let costs = [LaborCost {
            employee: Ref::new(Id::new()),
            side: CarriedSide::plain(Default::default()),
            amount: Amount::from_int(100),
        }];
        let a = allocate(&[], &BTreeMap::new(), &costs).unwrap();
        assert!(a.parts.is_empty());
        assert_eq!(a.without_hours, Amount::from_int(100));
    }
}
