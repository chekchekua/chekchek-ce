//! The number of employees in a month: the public API of the module for other modules
//! (`fop.staff_check`, рядок 9 of the ФОП declaration, the enterprise category) and рядок 091 of
//! J0500111.
//!
//! Average number of staff (середньооблікова кількість штатних працівників, Інструкція зі
//! статистики кількості працівників, наказ Держкомстату від 28.09.2005 № 286): the staff on the
//! list on every calendar day of the month, summed and divided by the days of the month (п. 3.2).
//! Not counted: external combined jobs and civil-law contractors; women on maternity leave and on
//! leave to care for a child. A person with several records counts once (the main record).
//!
//! * An employee hired part-time counts as a whole unit for every calendar day (п. 2.4.3: «за
//!   кожний календарний день як цілі одиниці»); the share of the paid time matters only for the
//!   full-time equivalent (розд. 4), which the tax form does not ask for.
//! * A day off, a holiday or a non-working day has the number of the previous working day
//!   (п. 3.2.1), by the production calendar of a five-day week (under martial law holidays are
//!   working days): an employee dismissed on Friday is still counted on Saturday and Sunday.
//! * The average is rounded to a whole number by the even-digit rule (додаток, п. 3: 2,5 → 2, 3,5 →
//!   4).
//! * Рядок 091.1 (J0500111, F0500111) and 101.1 (J0500110) are the «у тому числі» part of the
//!   average number of staff (Порядок № 4, розд. II підрозд. 1 п. 1; ред. від 06.02.2025, розд. III
//!   п. 1), so they are an average too: the staff on the list who have a disability on the day,
//!   counted the same way as the average (a day off takes the previous working day) and rounded by
//!   the same rule. An employee with a disability hired on 21.09 gives 10 / 30 = 0,33 → 0; one
//!   dismissed on Friday 25.09 gives 27 / 30 = 0,9 → 1.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kernel::{AvgHeadcount, Days};
use module_sdk_ledger::prelude::*;
use schemars::JsonSchema;
use serde::Serialize;

use crate::domain::count::Tally;
use crate::hr::model::calendar::Calendar;
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::person::PersonInfo;
use crate::hr::queries::employment::Timeline;
use crate::hr::queries::staff_days::{Card, ListRule, StaffRules};

/// The day an employee whose last day of work is `last` leaves the list: the first working day
/// after it (Інструкція № 286 п. 5.5 — a dismissal on 31.12 is of the next year).
pub fn leaves_list_on(calendar: &Calendar, last: Date) -> Date {
    let mut d = dates::next_day(last);
    for _ in 0..31 {
        if calendar.is_working_day(d) {
            return d;
        }
        d = dates::next_day(d);
    }
    d
}

/// Headcount of a month. Only [`headcount`] counts it, so a figure in a report or in another module
/// is always the one of Інструкція № 286; nobody else can put the numbers together:
///
/// ```compile_fail
/// use mod_payroll::hr::queries::headcount::Headcount;
/// fn forged(counted: Headcount) -> Headcount {
///     Headcount { average_rounded: 8, ..counted }
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "PayrollHeadcount", description = "Headcount of a month.")]
pub struct Headcount {
    period: Period,
    // The average of Інструкція № 286 п. 3.2; JSON has it with two decimals
    // (`AvgHeadcount::hundredths`). The doc line below is the schema description in `rpc.discover`.
    /// Average number of staff, unrounded.
    #[schemars(with = "Decimal")]
    average: AvgHeadcount,
    /// Average number of staff, rounded to a whole number (J0500111 рядок 091).
    average_rounded: i64,
    /// Staff on the list on the last day of the month.
    on_last_day: i64,
    /// Average number of staff with a disability, rounded to a whole number like
    /// [`Self::average_rounded`] (рядок 091.1 of J0500111 / F0500111, 101.1 of J0500110).
    disabled: i64,
    /// Individuals employed under labour contracts on any day of the month (main and combined).
    employees: i64,
    /// Civil-law contractors with an act in the month or a contract in force.
    gph: i64,
    /// The staff on the list summed over the calendar days of the month (the numerator of
    /// [`Self::average`], unrounded). It serves the Дія Сіті headcount, which adds the gig
    /// specialists ([`crate::payroll::queries::diia::compliance::month_headcount`]).
    #[serde(skip)]
    staff_days: i64,
}

impl Headcount {
    /// Average number of staff, rounded to a whole number (рядок 091 of J0500111).
    pub fn average_rounded(&self) -> i64 {
        self.average_rounded
    }

    /// Average number of staff with a disability, rounded to a whole number (рядок 091.1).
    pub fn disabled(&self) -> i64 {
        self.disabled
    }

    /// Staff on the list on the last day of the month.
    pub fn on_last_day(&self) -> i64 {
        self.on_last_day
    }

    /// Individuals employed under labour contracts on any day of the month.
    pub fn employees(&self) -> i64 {
        self.employees
    }

    /// The staff on the list summed over the calendar days of the month.
    pub fn days_on_list(&self) -> i64 {
        self.staff_days
    }

    /// A headcount for the tests of its JSON schema.
    #[cfg(test)]
    pub(crate) fn sample(period: Period) -> Self {
        Headcount {
            period,
            average: AvgHeadcount::ZERO,
            average_rounded: 0,
            on_last_day: 0,
            disabled: 0,
            employees: 0,
            gph: 0,
            staff_days: 0,
        }
    }
}

/// Headcount of an organization for a month.
pub fn headcount(ctx: &dyn PostingReads, org: &Id, p: Period) -> Result<Headcount> {
    let rules = StaffRules::load(ctx, org)?;
    let mut total = 0_i64;
    let mut on_last = BTreeSet::new();
    let mut disabled_days = 0_i64;
    let mut employees = BTreeSet::new();
    let mut gph = BTreeSet::new();

    // The main records of each person, with the person's card (for the disability): a person counts
    // once a day by any of them ([`staff_days`]).
    let mut persons: BTreeMap<String, Vec<(Employee, Timeline, PersonInfo)>> = BTreeMap::new();
    for emp in Employee::list(ctx, org)? {
        let tl = Timeline::load(ctx, org, &emp)?;
        let key = emp.person_key();
        if emp.employment.is_contractor() {
            if tl.employed_any(p.first_day(), p.last_day()) || has_gph_contract(ctx, &emp, p)? {
                gph.insert(key);
            }
            continue;
        }
        if tl.employed_any(p.first_day(), p.last_day()) {
            employees.insert(key.clone());
        }
        // A staff list counts people by their main records (external combined jobs are not staff).
        if emp.is_main() {
            // The disability on the day comes from the employee card or the person card, the same
            // source as the 8,41 % ESV rate (Закон № 2464-VI ч. 13 ст. 8), so рядок 091.1 of
            // J0500111 agrees with the rows of Д1 with КЗО 2.
            let info = PersonInfo::of(ctx, &emp)?;
            persons.entry(key).or_default().push((emp, tl, info));
        }
    }
    for (key, records) in &persons {
        let cards: Vec<Card<'_>> = records
            .iter()
            .map(|(e, tl, _)| Card {
                employee: &e.id,
                timeline: tl,
            })
            .collect();
        for day in rules.staff_days(ListRule::Instruction286, &cards, p) {
            total += 1;
            if let Some((emp, _, info)) =
                records.iter().find(|(e, _, _)| &e.id == day.card.employee)
                && info.disabled_on(emp, day.listed_on)
            {
                disabled_days += 1;
            }
        }
        if rules
            .listed_card(ListRule::Instruction286, &cards, p.last_day())
            .is_some()
        {
            on_last.insert(key.clone());
        }
    }
    let month_days = Days::new(i64::from(p.days()));

    // saturate: a month has 28–31 days, and `AvgHeadcount::of` is `None` only when there are no
    // days
    let average = AvgHeadcount::of(total, month_days).unwrap_or(AvgHeadcount::ZERO);

    // saturate: the same days of the month
    let disabled = AvgHeadcount::of(disabled_days, month_days).unwrap_or(AvgHeadcount::ZERO);
    Ok(Headcount {
        period: p,
        average,
        average_rounded: average.whole(),
        on_last_day: on_last.iter().tally(),
        disabled: disabled.whole(),
        employees: employees.iter().tally(),
        gph: gph.iter().tally(),
        staff_days: total,
    })
}

/// Whether the person works under a civil-law contract in the month (Порядок № 4, рядок 05: «за
/// якими здійснюється нараховування доходу за ознакою 102»), so a licence does not count.
fn has_gph_contract(ctx: &dyn PostingReads, emp: &Employee, p: Period) -> Result<bool> {
    if ctx
        .app()
        .catalog_meta(crate::payroll::GPH_CONTRACT)
        .is_none()
    {
        return Ok(false);
    }
    for c in ctx.catalog_items(crate::payroll::GPH_CONTRACT, emp.org.as_ref())? {
        if c.data.get_id("employee")? == Some(emp.id)
            && let (Some(f), Some(t)) = (c.data.get_date("from")?, c.data.get_date("to")?)
            && f <= p.last_day()
            && p.first_day() <= t
            && c.data_draft::<crate::payroll::GphContractData>()
                .strict()?
                .is_for_works()
        {
            return Ok(true);
        }
    }
    Ok(false)
}
