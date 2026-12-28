//! The waybills posted without the number of trips although the driver is paid by the trip: the
//! payroll counts one trip each and says so ([`of`]). A new waybill is not posted without it
//! ([`module_sdk_ledger::ports::PaidMeasures`]).

use std::collections::BTreeMap;

use module_sdk_ledger::ports::WorkMeasure;
use module_sdk_ledger::prelude::*;

use super::measured::{is_of, rated, works_of_month};
use crate::payroll::calc::{AccrualRow, Env};
use crate::payroll::extensions::output_rates::in_force;

/// By the employee and the month of the `rows` of a payroll (each with its place): the first row and
/// the text of the warning.
pub(crate) fn of(env: &Env<'_>, rows: &[(usize, AccrualRow)]) -> Result<Vec<(usize, String)>> {
    let mut out = Vec::new();
    for r in rated(env)? {
        if !r
            .rates
            .iter()
            .any(|rate| rate.measure == WorkMeasure::Trips)
        {
            continue;
        }
        let mut months: BTreeMap<Period, Vec<(usize, Id)>> = BTreeMap::new();
        for (at, row) in rows.iter().filter(|(_, row)| row.employee == r.employee.id) {
            if let Some(document) = row.source {
                months.entry(row.action).or_default().push((*at, document));
            }
        }

        for (p, documents) in months {
            let mut numbers = Vec::new();
            let mut first = None;
            for work in works_of_month(env.ctx, &env.org, p, p.last_day())? {
                let day = work.document.date;
                let is_paid = in_force(r.rates, WorkMeasure::Trips, None, day)
                    .is_some_and(|(_, rate)| !rate.pay.is_zero());
                if !work.is_assumed || !is_paid || !is_of(&work, r.employee.reference()) {
                    continue;
                }
                let row = documents.iter().find(|(_, d)| *d == work.document.id);
                if let Some((at, _)) = row {
                    first = first.or(Some(*at));
                    numbers.push(format!("№ {}", work.document.number));
                }
            }
            if let Some(at) = first {
                out.push((at, text(&r.employee.name, &numbers)));
            }
        }
    }
    Ok(out)
}

fn text(name: &str, numbers: &[String]) -> String {
    format!(
        "{name}: у подорожніх листах {} не вказано кількості рейсів, тож за кожним нараховано один рейс. Впишіть рейси в листи й заповніть зарплату знову",
        numbers.join(", ")
    )
}
