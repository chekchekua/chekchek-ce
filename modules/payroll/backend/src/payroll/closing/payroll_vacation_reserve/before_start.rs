//! The unused days earned before the start of the accounting that nobody confirmed: the program
//! counts the vacation rights from the hire, so without «Введення залишків відпусток»
//! (`hr.vacation_opening`) every day of the years before the start is unused, and the provision
//! covers it.

use super::*;
use crate::hr::KindBalance;
use module_sdk_ledger::kernel::{Exact, Percent, dates, format_amount_ua, format_date_ua, words};
use module_sdk_ledger::notice::NoticeCatalog as _;

/// The employees the message names; the table of the inventory has the rest.
const NAMED: usize = 10;

/// An employee hired before the start of the accounting without an opening balance of vacations.
pub(super) struct BeforeStart {
    employee: String,
    start: NaiveDate,
    /// The unused days earned before the start.
    pub(super) days: i64,
    /// The provision for these days.
    sum: Amount,
}

impl BeforeStart {
    /// The days before the start among the `unused` ones of an employee on the date of `rights`;
    /// none if the employee has an opening balance, was hired after the start or has used them.
    pub(super) fn of(
        ctx: &ReadCtx<'_>,
        org: &Id,
        (emp, tl): (&Employee, &Timeline),
        rights: &VacationRights,
        unused: i64,
    ) -> Result<Option<Self>> {
        let on = rights.date;
        let Some(start) = module_sdk_ledger::closing::accounting_start(ctx, org)? else {
            return Ok(None);
        };
        let hired_before = tl.employment_start(on).is_some_and(|hired| hired < start);
        if !hired_before || has_opening(rights) {
            return Ok(None);
        }

        let days = if on < start {
            unused
        } else {
            let at_start = vacation_rights(ctx, org, emp, tl, dates::prev_day(start), None)?;
            let since = earned(rights) - earned(&at_start);
            unused - whole_days(since.positive_part(), days_rounding(ctx, org, on)?)?
        };

        Ok((days > 0).then(|| BeforeStart {
            employee: emp.name.clone(),
            start,
            days,
            sum: Amount::ZERO,
        }))
    }

    /// The same with the provision of the days at the daily average `daily` and the ESV rate.
    pub(super) fn valued(mut self, daily: Exact, esv_rate: Percent) -> Self {
        let pay = daily * Exact::new(self.days.into());
        self.sum = Amount::new((pay + pay * esv_rate).decimal());
        self
    }

    /// The note of the row of the inventory.
    pub(super) fn note(&self) -> String {
        format!(
            "Залишку відпустки на початок обліку не введено: дні до {} — {}",
            format_date_ua(self.start),
            self.days
        )
    }
}

/// Whether the accountant entered an opening balance of the days the inventory counts.
fn has_opening(rights: &VacationRights) -> bool {
    inventoried(rights).any(|k| !k.opening.is_zero())
}

/// The days of the inventory earned from the hire to the date of the rights.
fn earned(rights: &VacationRights) -> FractionalDays {
    inventoried(rights).map(|k| k.accrued).sum()
}

fn inventoried(rights: &VacationRights) -> impl Iterator<Item = &KindBalance> {
    rights
        .work_years
        .iter()
        .flat_map(|y| &y.kinds)
        .filter(|k| INVENTORIED_KINDS.contains(&k.kind.as_str()))
}

/// Warns once in a closing about the days before the start of the accounting: whom they belong to
/// and what they add to the provision. The provision itself is not changed, because the days may
/// really be unused.
pub(super) fn before_start_diagnostic(people: &[BeforeStart], out: &mut StepOutcome) {
    let Some(first) = people.first() else {
        return;
    };
    let code = N::VacationReserveOpeningMissing;
    if out.diagnostics.iter().any(|d| d.code() == code.code()) {
        return;
    }

    let mut named: Vec<String> = people
        .iter()
        .take(NAMED)
        .map(|p| {
            format!(
                "{} — {} на {} грн",
                p.employee,
                days_text(p.days),
                format_amount_ua(p.sum)
            )
        })
        .collect();
    if people.len() > NAMED {
        named.push(format!("ще працівників: {}", people.len() - NAMED));
    }
    let days: i64 = people.iter().map(|p| p.days).sum();
    let sum: Amount = people.iter().map(|p| p.sum).sum();
    out.diagnostics.push(Diagnostic::from(Notice::new(
        code,
        format!(
            "Залишків відпусток на початок обліку ({}) не введено, тож дні, зароблені до нього, вважаються невикористаними: {}. Разом {} і {} грн забезпечення з ЄСВ. Якщо ці відпустки використано, внесіть їх документом «Введення залишків відпусток» до закриття місяця; якщо справді ні — нічого вносити не треба",
            format_date_ua(first.start),
            named.join("; "),
            days_text(days),
            format_amount_ua(sum)
        ),
    )));
}

fn days_text(days: i64) -> String {
    words::counted(days, ["день", "дні", "днів"])
}
