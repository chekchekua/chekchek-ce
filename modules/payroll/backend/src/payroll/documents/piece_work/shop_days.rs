//! Whose the revenue of a shop is on the day of a Z-report ([`ShopDays`]): the percent of an
//! employee's card ([`crate::payroll::extensions::output_rates::Commission`]) is taken from it.
//!
//! * КЗпП ст. 97 ч. 2: the enterprise sets the days and the sharing, so the card states them.
//!   Закон № 108/95 ст. 30 ч. 2: the employer keeps the record of the work done. Who worked on the
//!   day is the posted timesheet; the Z-report does not name the seller.
//! * Without a timesheet the days of the employment less the absences count, which the payroll
//!   warns of ([`without_timesheet`]). This cannot be right for two in one shop: each would get the
//!   days of the other's shift, so the fill refuses it ([`check`]), and a shared revenue too. The
//!   accrual for the first half of a month leaves the percent of such days out ([`unknown_shifts`]).

use std::collections::{BTreeSet, HashMap};

use chrono::NaiveDate;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kernel::trace::{Calc, Source, Val};
use module_sdk_ledger::kinds::Warehouse;
use module_sdk_ledger::ports::{MeasuredWork, WorkOf};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use super::measured::{Rated, rated, works_of_month};
use crate::domain::text::fmt_date;
use crate::hr::Employee;
use crate::payroll::calc::{AccrualRow, Env};
use crate::payroll::extensions::output_rates::{
    Commission, Pay, RevenueDays, RevenueSplit, in_force,
};

/// The part of the quantity of a document that is the employee's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Share {
    Whole,
    /// `part` of `whole`: one of the shift, or the hours of those of the shift.
    Part {
        part: Exact,
        whole: Exact,
    },
}

impl Share {
    /// The quantity of the employee; a part of the revenue is rounded to the kopeck.
    pub(super) fn of_t(self, c: &mut Calc, quantity: Val) -> Result<Val> {
        let Share::Part { part, whole } = self else {
            return Ok(quantity);
        };
        let part = c.coef("shiftPart", part.decimal(), Source::Input);
        let whole = c.coef("shiftWhole", whole.decimal(), Source::Input);
        let taken = c.mul(&quantity, &part);
        let taken = c
            .div(&taken, &whole)
            .ok_or_else(|| Error::internal("поділ виручки дня: у зміни немає годин"))?;
        Ok(c.money(&taken))
    }
}

/// An employee whose percent is taken from the revenue of a day because he worked on it.
struct Seller {
    employee: Id,
    name: String,
    split: RevenueSplit,
    /// The hours by the posted timesheet; `None` when the month has none.
    hours: Option<Exact>,
}

/// The sellers of the days of the Z-reports of a month, by the report.
#[derive(Default)]
pub(super) struct ShopDays(HashMap<Id, Vec<Seller>>);

impl ShopDays {
    /// Those of `rated` who worked on the days of the shop documents among `works` and are paid from
    /// the revenue of the days worked.
    pub(super) fn read(env: &Env<'_>, rated: &[Rated<'_>], works: &[MeasuredWork]) -> Result<Self> {
        let mut out = HashMap::new();
        for of_document in works.chunk_by(|a, b| a.document.id == b.document.id) {
            let Some(work) = of_document.first() else {
                continue;
            };
            let day = work.document.date;
            let mut sellers = Vec::new();
            for r in rated.iter().filter(|r| r.timeline.is_employed_on(day)) {
                let Some(split) = split_by_worked_days(r, of_document) else {
                    continue;
                };
                let hours = match presence(env, r.employee, day)? {
                    Presence::Absent => continue,
                    Presence::Hours(hours) => Some(hours),
                    Presence::NoTimesheet => None,
                };
                sellers.push(Seller {
                    employee: r.employee.id,
                    name: r.employee.name.clone(),
                    split,
                    hours,
                });
            }
            if !sellers.is_empty() {
                out.insert(work.document.id, sellers);
            }
        }
        Ok(ShopDays(out))
    }

    /// The part of the revenue by `work` that the percent of `employee` is taken from; `None` when
    /// the day is not his.
    pub(super) fn share(
        &self,
        work: &MeasuredWork,
        employee: &Id,
        commission: Commission,
    ) -> Option<Share> {
        if commission.days == RevenueDays::WholeMonth {
            return Some(Share::Whole);
        }
        let shift = self.0.get(&work.document.id)?;
        let seller = shift.iter().find(|s| s.employee == *employee)?;

        let sharing = || shift.iter().filter(|s| s.split != RevenueSplit::Each);
        // Hours not known are refused by [`check`] before the rows reach a document.
        let one = Exact::from(Qty::from_int(1));
        let hours = |s: &Seller| match s.hours {
            Some(hours) => hours,
            None => one,
        };
        let (part, whole) = match commission.split {
            RevenueSplit::Each => return Some(Share::Whole),
            RevenueSplit::Equally => (one, sharing().map(|_| one).sum::<Exact>()),
            RevenueSplit::ByHours => (hours(seller), sharing().map(hours).sum::<Exact>()),
        };
        if part == whole {
            return Some(Share::Whole);
        }
        Some(Share::Part { part, whole })
    }
}

/// How the revenue of the document is shared for an employee paid from the days worked; `None`
/// without such a percent in force. Of two measures, the one that shares it comes first.
fn split_by_worked_days(r: &Rated<'_>, of_document: &[MeasuredWork]) -> Option<RevenueSplit> {
    let mut out = None;
    for work in of_document {
        let Some(shop) = shop_of(work) else {
            continue;
        };
        let rate = in_force(r.rates, work.measure, Some(shop), work.document.date);
        let Some(Pay::OfRevenue(commission)) = rate.map(|(_, rate)| rate.pay) else {
            continue;
        };
        let is_paid = !commission.percent.is_zero();
        if is_paid && commission.days == RevenueDays::WorkedDays {
            match out {
                None | Some(RevenueSplit::Each) => out = Some(commission.split),
                Some(RevenueSplit::Equally | RevenueSplit::ByHours) => {}
            }
        }
    }
    out
}

fn shop_of(work: &MeasuredWork) -> Option<Ref<Warehouse>> {
    match work.of {
        WorkOf::Shop(warehouse) => Some(warehouse),
        WorkOf::Employee(_) => None,
    }
}

/// Whether an employee worked on a day.
enum Presence {
    Absent,
    /// The hours by the posted timesheet.
    Hours(Exact),
    /// No timesheet of the month and no absence on the day.
    NoTimesheet,
}

fn presence(env: &Env<'_>, employee: &Employee, day: NaiveDate) -> Result<Presence> {
    if let Some(sheet) = env.sheet_hours(&employee.id, Period::of(day))? {
        let worked = sheet.worked_by_date.get(&day).copied().map(Exact::new);
        return Ok(match worked.filter(|h| *h > Exact::default()) {
            Some(hours) => Presence::Hours(hours),
            None => Presence::Absent,
        });
    }
    let absences = env.salary_absences(&employee.id)?;
    if absences.iter().any(|a| a.from <= day && day <= a.to) {
        return Ok(Presence::Absent);
    }
    Ok(Presence::NoTimesheet)
}

/// The Z-reports of the months of `rows` with their sellers, when a row is paid from one.
fn days_of_rows<'r>(
    env: &Env<'_>,
    rows: impl Iterator<Item = &'r AccrualRow>,
) -> Result<Vec<(Period, Vec<MeasuredWork>, ShopDays)>> {
    let rated = rated(env)?;
    let on_revenue = |employee: &Id| {
        rated.iter().any(|r| {
            r.employee.id == *employee && r.rates.iter().any(|rate| rate.measure.is_revenue())
        })
    };
    let months: BTreeSet<Period> = rows
        .filter(|row| row.source.is_some() && on_revenue(&row.employee))
        .map(|row| row.action)
        .collect();

    let mut out = Vec::new();
    for p in months {
        let works = works_of_month(env.ctx, &env.org, p, p.last_day())?;
        let days = ShopDays::read(env, &rated, &works)?;
        out.push((p, works, days));
    }
    Ok(out)
}

/// A day of a shop whose percent goes to two or more employees, or is shared, while a timesheet
/// does not say which of them worked.
pub(crate) struct UnknownShift {
    p: Period,
    work: MeasuredWork,
    shift: Vec<Seller>,
}

/// The shifts among those the `rows` are paid from that nobody knows.
pub(crate) fn unknown_shifts(env: &Env<'_>, rows: &[AccrualRow]) -> Result<Vec<UnknownShift>> {
    let mut out = Vec::new();
    for (p, works, mut days) in days_of_rows(env, rows.iter())? {
        for work in works {
            let Some(shift) = days.0.remove(&work.document.id) else {
                continue;
            };
            let is_known = shift.iter().all(|s| s.hours.is_some());
            let needs_timesheet =
                shift.len() > 1 || shift.iter().any(|s| s.split != RevenueSplit::Each);
            let day = UnknownShift { p, work, shift };
            if needs_timesheet && !is_known && rows.iter().any(|row| day.pays(row)) {
                out.push(day);
            }
        }
    }
    Ok(out)
}

/// Refuses the filled `rows` of a month when the pay from the revenue of a day needs a timesheet
/// that is not posted.
pub(crate) fn check(env: &Env<'_>, rows: &[AccrualRow]) -> Result<()> {
    match unknown_shifts(env, rows)?.first() {
        Some(day) => Err(Error::business(day.refusal(env)?)),
        None => Ok(()),
    }
}

impl UnknownShift {
    /// Whether the row is the pay of one of the shift from the revenue of the day.
    pub fn pays(&self, row: &AccrualRow) -> bool {
        row.source == Some(self.work.document.id)
            && self.shift.iter().any(|s| s.employee == row.employee)
    }

    pub fn date(&self) -> NaiveDate {
        self.work.document.date
    }

    /// Those without a timesheet.
    pub fn unknown(&self) -> impl Iterator<Item = &str> {
        self.shift
            .iter()
            .filter(|s| s.hours.is_none())
            .map(|s| s.name.as_str())
    }

    pub fn refusal(&self, env: &Env<'_>) -> Result<String> {
        let shop = match shop_of(&self.work) {
            Some(warehouse) => env.ctx.catalog_item(&warehouse.id())?.name,
            None => String::new(),
        };
        let date = fmt_date(self.work.document.date);
        let why = if self.shift.len() > 1 {
            format!("відсоток від виручки «{shop}» за {date} мають кілька працівників")
        } else {
            format!("виручка «{shop}» за {date} за розцінкою ділиться між тими, хто працював")
        };
        Ok(format!(
            "Проведіть табель за {}: {why}, а табеля немає ({}), тож невідомо, хто працював того дня. Якщо працівники працюють у різних магазинах, вкажіть у їхніх розцінках склад магазину",
            self.p.label_ua(),
            self.unknown().collect::<Vec<_>>().join(", ")
        ))
    }
}

/// What the accrual for the first half says of the rows it has `left_out` for the shifts of
/// `unknown`: one text for each employee.
pub(crate) fn left_out_texts(
    env: &Env<'_>,
    unknown: &[UnknownShift],
    left_out: &[AccrualRow],
) -> Result<Vec<String>> {
    const ADVICE: &str = "Проведіть табель за 1–15 число і заповніть документ знову або залиште як є: відсоток нарахує зарплата за місяць, коли табель буде проведено";
    left_out_advised(env, unknown, left_out, ADVICE)
}

/// [`left_out_texts`] of the rows of one month with the `advice` of another document.
pub(super) fn left_out_advised(
    env: &Env<'_>,
    unknown: &[UnknownShift],
    left_out: &[AccrualRow],
    advice: &str,
) -> Result<Vec<String>> {
    let employees: BTreeSet<Id> = left_out.iter().map(|row| row.employee).collect();
    let mut out = Vec::new();
    for employee in employees {
        let rows: Vec<&AccrualRow> = left_out
            .iter()
            .filter(|row| row.employee == employee)
            .collect();
        let days: Vec<&UnknownShift> = unknown
            .iter()
            .filter(|day| rows.iter().any(|row| day.pays(row)))
            .collect();
        let Some(first) = days.first() else {
            continue;
        };

        let dates: BTreeSet<NaiveDate> = days.iter().map(|day| day.work.document.date).collect();
        let dates: Vec<String> = dates.into_iter().map(fmt_date).collect();
        let nobody_knows: BTreeSet<&str> = days.iter().flat_map(|day| day.unknown()).collect();
        out.push(format!(
            "{}: відсоток від виручки за {} не нараховано. Його отримують ті, хто працював того дня, а табеля за {} немає ({}). {advice}",
            env.ctx.catalog_item(&employee)?.name,
            dates.join(", "),
            first.p.label_ua(),
            nobody_knows.into_iter().collect::<Vec<_>>().join(", "),
        ));
    }
    out.sort();
    Ok(out)
}

/// The employees of the `rows` of a payroll (each with its place) paid from the revenue of all the
/// days without a timesheet: the first row of each month and the text of the warning.
pub(crate) fn without_timesheet(
    env: &Env<'_>,
    rows: &[(usize, AccrualRow)],
) -> Result<Vec<(usize, String)>> {
    let mut out = Vec::new();
    for (p, _, days) in days_of_rows(env, rows.iter().map(|(_, row)| row))? {
        let mut named = BTreeSet::new();
        for (at, row) in rows.iter().filter(|(_, row)| row.action == p) {
            let shift = row.source.and_then(|document| days.0.get(&document));
            let Some(seller) = shift
                .into_iter()
                .flatten()
                .find(|s| s.employee == row.employee && s.hours.is_none())
            else {
                continue;
            };
            if named.insert(seller.employee) {
                out.push((*at, all_days(&seller.name, p)));
            }
        }
    }
    Ok(out)
}

fn all_days(name: &str, p: Period) -> String {
    format!(
        "{name}: табеля за {} немає, тож відсоток пораховано з виручки всіх днів, крім відпусток, лікарняних та інших відсутностей. Якщо продавці працюють змінами, проведіть табель і заповніть зарплату знову",
        p.label_ua()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use module_sdk_ledger::kernel::Percent;
    use module_sdk_ledger::kernel::trace::DocRef;
    use module_sdk_ledger::ports::WorkMeasure;
    use rust_decimal_macros::dec;

    fn report() -> MeasuredWork {
        let date = NaiveDate::from_ymd_opt(2026, 11, 10).unwrap();
        MeasuredWork {
            document: DocRef::new(Id::new(), "sample", "1", date),
            of: WorkOf::Shop(Ref::<Warehouse>::new(Id::new())),
            measure: WorkMeasure::Revenue,
            quantity: Exact::new(dec!(120000)),
            is_assumed: false,
        }
    }

    fn seller(split: RevenueSplit, hours: i64) -> Seller {
        Seller {
            employee: Id::new(),
            name: String::new(),
            split,
            hours: Some(Qty::from_int(hours).into()),
        }
    }

    fn taken(days: &ShopDays, work: &MeasuredWork, employee: &Id, split: RevenueSplit) -> Exact {
        let commission = Commission {
            percent: Percent::new(dec!(3)),
            days: RevenueDays::WorkedDays,
            split,
        };
        let share = days.share(work, employee, commission).unwrap();
        let mut c = Calc::off();
        let quantity = c.operand(
            "revenue",
            work.quantity.decimal(),
            module_sdk_ledger::kernel::trace::Unit::Money,
            Source::Input,
        );
        Exact::new(share.of_t(&mut c, quantity).unwrap().decimal())
    }

    /// 120 000,00 of a day: a whole shift of 8 hours and a half of one.
    #[test]
    fn the_revenue_of_a_day_is_shared_as_the_card_says() {
        for (split, first, second) in [
            (RevenueSplit::Each, dec!(120000), dec!(120000)),
            (RevenueSplit::Equally, dec!(60000), dec!(60000)),
            (RevenueSplit::ByHours, dec!(80000), dec!(40000)),
        ] {
            let work = report();
            let shift = vec![seller(split, 8), seller(split, 4)];
            let of = [shift[0].employee, shift[1].employee];
            let days = ShopDays(HashMap::from([(work.document.id, shift)]));
            assert_eq!(
                taken(&days, &work, &of[0], split),
                Exact::new(first),
                "{split:?}"
            );
            assert_eq!(
                taken(&days, &work, &of[1], split),
                Exact::new(second),
                "{split:?}"
            );
        }
    }

    /// A manager with the whole revenue of a day takes nothing off those who share it.
    #[test]
    fn those_with_the_whole_revenue_are_not_among_the_sharing() {
        let work = report();
        let shift = vec![
            seller(RevenueSplit::Each, 8),
            seller(RevenueSplit::Equally, 8),
        ];
        let sharing = shift[1].employee;
        let days = ShopDays(HashMap::from([(work.document.id, shift)]));
        assert_eq!(
            taken(&days, &work, &sharing, RevenueSplit::Equally),
            Exact::new(dec!(120000))
        );
    }
}
