//! The Day part of the volume people: on the first day of a month it plans the month's events
//! (hires, vacations, sick leaves, the March raise, dismissals) from the stream
//! `payroll.plan`; on every day it pays what is due and posts the events of the day; on the last
//! working day the acts of the gig specialists and the contractors.
//!
//! The rules:
//! * hires a year — [`Profile::hires`] per mille of the headcount, more in September and March;
//!   the order on the Friday before the first working Monday, the notice J3001005 filed the same
//!   day (КЗпП ст. 24 ч. 3, постанова КМУ № 413: before the work starts);
//! * the advance (ч. 1 ст. 24 Закону «Про оплату праці»: the wages at least twice a month, at most
//!   16 days apart; ст. 115 КЗпП): the salary of the first half of the month for the working days
//!   worked by the whole staff — the program's own calculation «Нарахування за першу половину
//!   місяця» (`payroll.preview {firstHalf}`) — accrued on [`advance_day`], the last working day
//!   of the 1st–15th, and paid on [`advance_pay_day`], the 20th or the working day before it
//!   (ч. 3 ст. 24: «напередодні»), with its ПДФО and ВЗ withheld and due on the day of the payout
//!   (ПКУ пп. 168.1.2) and its ЄСВ (абз. 2 ч. 8 ст. 9 Закону № 2464-VI); the payroll of the month
//!   counts it in and the story's part «Зарплата попереднього місяця» pays the rest on the 5th
//!   (`super::super::WAGES_DAY`);
//! * dismissals a year — [`Profile::dismissals`] per mille, after four months of work, «за
//!   власним бажанням» (ст. 38 КЗпП), with the compensation of all the unused vacation paid on
//!   the day (ст. 83, 116 КЗпП) and the salary of the days of the month: the month's dismissals
//!   are on [`advance_day`], so the accrual of the first half pays the salary of their days too
//!   (one such accrual a month, `payroll.salary_advance`) — all of it paid on the day;
//! * the annual vacation: 24 calendar days a year (ст. 6 Закону «Про відпустки») in one or two
//!   parts, 45 % of them in June–August, after six months of work (ст. 10), from a Monday; from
//!   September on whoever has had less than fourteen days this year goes first (ст. 11, 12: the
//!   vacation is given every year, a part of it at least 14 days long); the order a week before
//!   and the pay with it (ст. 21: no later than three days before);
//! * sick leaves: about 6 % of the staff a month, more in winter, 3–5 days — the days the
//!   employer pays (ст. 22 Закону № 1105-XIV), accrued by the payroll of the month;
//! * March: a raise of 5–12 % for 60 % of the staff (an order «Кадрове переведення» with the
//!   new salary);
//! * the acts of the gig specialists and the contractors on the last working day of a month at
//!   the rate ± 10 %, paid within five days.
//!
//! A payment the money of the current account does not cover on its day waits for a later
//! working day ([`State::due`]).

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate};
use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::demo::TaxDue;
use module_sdk_ledger::demo::generators::people::Sex;
use module_sdk_ledger::demo::vol::{StaffKind, VolStaff};
use module_sdk_ledger::demo::{Demo, id_of};
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kernel::{Percent, Rounding};
use module_sdk_ledger::kinds::{Employee, Tax};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Body, Kind, Ref, TypedRow};
use serde::{Deserialize, Serialize};

mod advance;
mod plan;

use super::staff::{self, Card, OPENING, OpeningWages, PEOPLE_NEXT};
use super::{Profile, profile, round_to};
use crate::domain::count::Tally;
use crate::hr::documents::hire::Hire;
use crate::hr::documents::hr_transfer::HrTransfer;
use crate::hr::documents::vacation::Vacation;
use crate::hr::model::catalogs::employee::EmployeeTerms;
use crate::hr::queries::staffing::{Place, VacancyRow, vacancies};
use crate::hr::regforms::j3001005::hire_notice_form;
use crate::payroll::documents::gph_act::GphActHeader;
use crate::payroll::documents::salary_payment::{PaymentLine, SalaryPayment, SalaryPaymentTables};
use crate::payroll::documents::sick_leave::{SickCause, SickLeave, SickLeaveHeader};
use crate::payroll::model::catalogs::accrual_kind::SickPercent;
use crate::setup::demo::{
    WithheldRow, get_doc, hire_header, owe_withheld, tax, tax_rows, transfer_header,
    vacation_header,
};
pub(in crate::setup::demo::volume) use advance::advance_taxes;
pub(crate) use advance::pay_kept;
use advance::{advance, advance_day, advance_pay_day, kept_back, pay_advance};
use plan::plan;

/// The state that the volume people keep between days.
pub const STATE: &str = "payroll.vol.hr";

/// What happens on a day of the month.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
enum Event {
    /// A hire order dated `date`; the work starts on `start`.
    Hire { date: NaiveDate, start: NaiveDate },
    /// The order of an annual vacation from `start` for `days` calendar days, paid with it.
    Vacation {
        date: NaiveDate,
        employee: Id,
        start: NaiveDate,
        days: u32,
    },
    /// A sick leave `start..=end`, its document on `date` (the next working day).
    Sick {
        date: NaiveDate,
        employee: Id,
        start: NaiveDate,
        end: NaiveDate,
    },
    /// A salary raise by `per_mille`, effective on `date`.
    Raise {
        date: NaiveDate,
        employee: Id,
        per_mille: u32,
    },
    /// The dismissal on `date`.
    Dismissal { date: NaiveDate, employee: Id },
}

impl Event {
    fn date(&self) -> NaiveDate {
        match self {
            Event::Hire { date, .. }
            | Event::Vacation { date, .. }
            | Event::Sick { date, .. }
            | Event::Raise { date, .. }
            | Event::Dismissal { date, .. } => *date,
        }
    }
}

/// A document to pay «на підставі» it from `date` on.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Due {
    doc: Id,
    date: NaiveDate,
    /// Paid less than the document's net by this for an employee (the tax the monthly payroll
    /// adds, see [`advance`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    less: Vec<(Id, Amount)>,
    /// Whose rows the payment covers (the accrual of the first half is paid to the people leaving
    /// on its own day, to the others on [`advance_pay_day`]).
    #[serde(default, skip_serializing_if = "Who::is_all")]
    who: Who,
}

/// Which rows of a document a payment pays: everybody's, only those of `only`, or everybody's
/// except those of `except`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Who {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    only: Option<Vec<Id>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    except: Vec<Id>,
}

impl Who {
    fn only(employees: Vec<Id>) -> Who {
        Who {
            only: Some(employees),
            except: Vec::new(),
        }
    }

    fn except(employees: Vec<Id>) -> Who {
        Who {
            only: None,
            except: employees,
        }
    }

    fn is_all(&self) -> bool {
        self.only.is_none() && self.except.is_empty()
    }

    fn pays(&self, employee: Id) -> bool {
        self.only.as_ref().is_none_or(|o| o.contains(&employee)) && !self.except.contains(&employee)
    }
}

/// The accrual of the first half of the running month, posted on [`advance_day`]: paid to the
/// people dismissed that day (`paid`) on it, to the others on [`advance_pay_day`].
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Advance {
    doc: Id,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    paid: Vec<Id>,
}

/// What a final settlement kept back from `employee`'s salary for `period` (the rounding the
/// monthly payroll was expected to add to the taxes, [`month_rounding`]). Whatever part the payroll
/// did not take is paid with the wages of the month ([`pay_kept`]).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Kept {
    employee: Id,
    period: Period,
    amount: Amount,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    /// The month planned.
    #[serde(default)]
    period: Option<Period>,
    /// The month's events still to be done, ordered by date.
    #[serde(default)]
    events: Vec<Event>,
    /// The last day an employee is away (a vacation, a sick leave).
    #[serde(default)]
    busy: BTreeMap<Id, NaiveDate>,
    /// The vacation days an employee took in a calendar year: `(year, days)`.
    #[serde(default)]
    used: BTreeMap<Id, (i32, u32)>,
    /// The payments waiting for money.
    #[serde(default)]
    due: Vec<Due>,
    /// Whether the salaries of the month before the calendar have been paid.
    #[serde(default)]
    opening_paid: bool,
    /// The accrual of the first half of the month not yet paid to the staff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    advance: Option<Advance>,
    /// The kopecks the final settlements kept back, until the wages of their month are paid.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    kept: Vec<Kept>,
}

impl State {
    fn load(demo: &Demo<'_, '_>) -> Result<State> {
        match demo.get(STATE) {
            None => Ok(State::default()),
            Some(v) => serde_json::from_value(v.clone())
                .map_err(|e| Error::internal(format!("{STATE}: {e}"))),
        }
    }

    fn used_in(&self, employee: Id, year: i32) -> u32 {
        match self.used.get(&employee) {
            Some((y, d)) if *y == year => *d,
            _ => 0,
        }
    }

    fn take_vacation(&mut self, employee: Id, year: i32, days: u32) {
        let used = self.used_in(employee, year);
        self.used.insert(employee, (year, used + days));
    }

    fn free_from(&self, employee: Id, date: NaiveDate) -> bool {
        self.busy.get(&employee).is_none_or(|b| *b < date)
    }
}

pub(super) fn day(demo: &mut Demo<'_, '_>) -> Result<()> {
    let profile = profile(demo)?;
    let today = demo.today_of_run();
    let mut state = State::load(demo)?;
    if state.period != Some(Period::of(today)) {
        plan(demo, profile, &mut state, today)?;
    }
    if today.month() == 1 && today.day() == 1 && demo.calendar_index() > 0 {
        let staff: Vec<VolStaff> = demo.vol()?;
        staff::contracts(demo, &staff, today)?;
    }
    if dates::is_weekday(today) {
        opening_wages(demo, profile, &mut state, today)?;
        pay_due(demo, &mut state, today)?;
        let (now, later): (Vec<Event>, Vec<Event>) = std::mem::take(&mut state.events)
            .into_iter()
            .partition(|e| e.date() <= today);
        state.events = later;
        let leaving: Vec<Id> = now
            .iter()
            .filter_map(|e| match e {
                Event::Dismissal { employee, .. } => Some(*employee),
                Event::Hire { .. }
                | Event::Vacation { .. }
                | Event::Sick { .. }
                | Event::Raise { .. } => None,
            })
            .collect();
        for (i, event) in now.into_iter().enumerate() {
            run(demo, profile, &mut state, event, today, i)?;
        }
        let month = Period::of(today);
        // Dismissals are planned on the day of the advance ([`plan`]). One that an earlier build
        // planned on another day (a database created then and continued) is skipped, because the
        // salary for its days would need a second accrual of the first half.
        if today == advance_day(month)? {
            advance(demo, profile, &mut state, today, &leaving)?;
        }
        if today == advance_pay_day(month)? {
            pay_advance(demo, profile, &mut state, today)?;
        }
        if last_working_day(today) == today {
            acts(demo, &mut state, today)?;
        }
    }
    demo.put(STATE, &state)
}

// ---- the plan of a month --------------------------------------------------------------------

fn working_days(from: NaiveDate, to: NaiveDate) -> Vec<NaiveDate> {
    from.iter_days()
        .take_while(|d| *d <= to)
        .filter(|d| dates::is_weekday(*d))
        .collect()
}

fn last_working_day(date: NaiveDate) -> NaiveDate {
    let p = Period::of(date);
    working_days(p.first_day(), p.last_day())
        .last()
        .copied()
        .unwrap_or_else(|| p.last_day())
}

fn next_working_day(date: NaiveDate) -> NaiveDate {
    let mut d = date + Duration::days(1);
    while !dates::is_weekday(d) {
        d += Duration::days(1);
    }
    d
}

/// The people on the staff on `date` (hired, not dismissed), in the order of the list.
fn on_staff(staff: &[VolStaff], date: NaiveDate) -> Vec<&VolStaff> {
    staff
        .iter()
        .filter(|s| s.kind == StaffKind::Staff && s.hired <= date && s.dismissed.is_none())
        .collect()
}

// ---- the events -----------------------------------------------------------------------------

fn run(
    demo: &mut Demo<'_, '_>,
    profile: &Profile,
    state: &mut State,
    event: Event,
    today: NaiveDate,
    i: usize,
) -> Result<()> {
    match event {
        Event::Hire { start, .. } => hire(demo, profile, today, start),
        Event::Vacation {
            employee,
            start,
            days,
            ..
        } => vacation(demo, profile, state, today, employee, start, days),
        Event::Sick {
            employee,
            start,
            end,
            ..
        } => sick(demo, state, today, employee, (start, end), i),
        Event::Raise {
            employee,
            per_mille,
            ..
        } => raise(demo, profile, today, employee, per_mille),
        // All dismissals of a day run together ([`advance`]).
        Event::Dismissal { .. } => Ok(()),
    }
}

/// Returns the person if they are on the staff on `date`.
fn employed(demo: &Demo<'_, '_>, employee: Id, date: NaiveDate) -> Result<Option<VolStaff>> {
    Ok(demo
        .vol::<VolStaff>()?
        .into_iter()
        .find(|s| s.employee == employee && s.hired <= date && s.dismissed.is_none()))
}

/// Changes the person in `vol.staff`.
fn update(demo: &mut Demo<'_, '_>, employee: Id, f: impl FnOnce(&mut VolStaff)) -> Result<()> {
    let mut staff: Vec<VolStaff> = demo.vol()?;
    if let Some(s) = staff.iter_mut().find(|s| s.employee == employee) {
        f(s);
    }
    demo.vol_set(&staff)
}

/// A hire on a vacant unit of the staffing table: on the position of a colleague drawn from the
/// staff, at about the colleague's salary (± 5 %, not below the minimum wage). Nobody is hired
/// when no position of the volume people has a free unit on the day the work starts.
fn hire(
    demo: &mut Demo<'_, '_>,
    profile: &Profile,
    today: NaiveDate,
    start: NaiveDate,
) -> Result<()> {
    let staff: Vec<VolStaff> = demo.vol()?;
    let (_, units) = vacancies(&demo.ctx.read(), &demo.org, start)?;
    let free: Vec<Place> = units
        .iter()
        .filter(|u| u.vacant >= crate::setup::demo::one_unit())
        .map(VacancyRow::place)
        .collect();
    let colleagues: Vec<&VolStaff> = on_staff(&staff, today)
        .into_iter()
        .filter(|s| free.contains(&Place::of(Ref::new(s.division), Ref::new(s.position))))
        .collect();
    if colleagues.is_empty() {
        return Ok(());
    }
    let n = staff::next(demo, PEOPLE_NEXT)?;

    // A separate stream for each person, so that two hires on one day differ.
    let mut rng = demo.rng("payroll.hire").fork(&n.to_string());
    let Some(like) = rng.pick(&colleagues).map(|s| (*s).clone()) else {
        return Ok(());
    };
    let card = demo.ctx.catalog_item_of(Employee::CODE, &like.employee)?;
    let account = card.data.read(EmployeeTerms::F.expense)?.map(|a| a.account);
    let min_wage = crate::payroll::model::rates::min_wage(&demo.ctx.read(), start)?;
    let salary = round_to(
        super::per_mille(like.salary, rng.range_u32(950, 1050)),
        profile.round.min(500),
    )
    .max_of(min_wage);
    let sex = if rng.chance(450) {
        Sex::Female
    } else {
        Sex::Male
    };
    let staff::NewPerson { employee, person } = staff::card(
        demo,
        Card {
            n,
            sex,
            on: start,
            kind: StaffKind::Staff,
            account: account.unwrap_or_else(|| acc::ADMINISTRATIVE_EXPENSES.account()),
            division: like.division,
            position: like.position,
            salary,
            hired_before: false,
        },
    )?;
    let order = demo.post(
        Hire::CODE,
        today,
        hire_header(Ref::new(employee), start, Ref::new(like.position), salary).into(),
        Body::new().into(),
    )?;

    // Files the notice of the hire to the tax office before the work starts (J3001005, of
    // a sole proprietor F3001005).
    let org = demo.org;
    let kind = OrgKind::of(&demo.ctx.catalog_item(&org)?)?;
    let params = RegformExport {
        org,
        form: hire_notice_form(kind),
        period: Period::of(start),
        document: id_of(&order)?,
    };
    demo.call("regforms.export", serde_json::to_value(params)?)?;

    // The notice of the hire to the ТЦК of a man on the military registration (a woman needs none).
    if sex == Sex::Male {
        crate::setup::demo::military::notify_tck(demo, today)?;
    }
    demo.vol_push(&VolStaff {
        employee,
        person,
        division: like.division,
        position: like.position,
        salary,
        hired: start,
        kind: StaffKind::Staff,
        dismissed: None,
    })
}

/// The parameters of `regforms.export` for a document's form.
#[derive(Serialize)]
struct RegformExport {
    org: Id,
    form: &'static str,
    period: Period,
    document: Id,
}

fn vacation(
    demo: &mut Demo<'_, '_>,
    profile: &Profile,
    state: &mut State,
    today: NaiveDate,
    employee: Id,
    start: NaiveDate,
    days: u32,
) -> Result<()> {
    if employed(demo, employee, today)?.is_none() {
        return Ok(());
    }
    let end = start + Duration::days(i64::from(days) - 1);
    let order = demo.post(
        Vacation::CODE,
        today,
        vacation_header(employee, (start, end)).into(),
        Body::new().into(),
    )?;
    state.take_vacation(employee, start.year(), days);
    state.busy.insert(employee, end);
    let doc = id_of(&order)?;
    let less = kept_back(demo, profile, state, Period::of(today), &[employee])?;
    if !pay(demo, doc, today, &less, &Who::default())? {
        state.due.push(Due {
            doc,
            date: today,
            less,
            who: Who::default(),
        });
    }
    Ok(())
}

fn sick(
    demo: &mut Demo<'_, '_>,
    state: &mut State,
    today: NaiveDate,
    employee: Id,
    (start, end): (NaiveDate, NaiveDate),
    i: usize,
) -> Result<()> {
    if employed(demo, employee, start)?.is_none() {
        return Ok(());
    }
    let percent = demo
        .ctx
        .catalog_item_of(Employee::CODE, &employee)?
        .data
        .read(EmployeeTerms::F.sick_pay_percent)?
        // saturate: the generated cards without a percent have the whole benefit
        .unwrap_or_else(|| "100".to_string());

    // The number of the electronic certificate: the date and a random serial number.
    let serial = demo
        .rng("payroll.sick")
        .fork(&i.to_string())
        .range(1000, 9999);
    let percent = SickPercent::parse(&percent)
        .ok_or_else(|| Error::internal(format!("некоректний відсоток лікарняного «{percent}»")))?;
    let f = SickLeaveHeader::F;
    let mut header = Row::new();
    header.write(f.employee, Ref::new(employee));
    header.write(
        f.certificate,
        format!("ЕЛН № {}{serial}", start.format("%y%m%d")),
    );
    header.write(f.cause, SickCause::Illness);
    header.write(f.start_date, start);
    header.write(f.end_date, end);
    header.write(f.percent, percent);
    header.write(f.claim_date, today);
    demo.post(
        SickLeave::CODE,
        today,
        Value::Object(header),
        Value::Object(Row::new()),
    )?;
    state.busy.insert(employee, end);
    Ok(())
}

fn raise(
    demo: &mut Demo<'_, '_>,
    profile: &Profile,
    today: NaiveDate,
    employee: Id,
    per_mille: u32,
) -> Result<()> {
    let Some(s) = employed(demo, employee, today)? else {
        return Ok(());
    };
    let salary = round_to(super::per_mille(s.salary, per_mille), profile.round);
    if salary <= s.salary {
        return Ok(());
    }
    demo.post_commented(
        HrTransfer::CODE,
        today,
        "Щорічне підвищення окладу",
        transfer_header(Ref::new(employee), today, Ref::new(s.position), salary).into(),
        Body::new().into(),
    )?;
    update(demo, employee, |s| s.salary = salary)
}

/// Returns `employee`'s annual vacation days earned by `date` minus the days used, as the program
/// counts them (`payroll.vacationBalance.get`: `entitled − used`, by working years from the hire,
/// ст. 6, 9 Закону «Про відпустки»; its `unused` is never below zero). A negative result means days
/// were taken ahead of being earned (the dismissal would reverse their pay).
fn unused_days(demo: &mut Demo<'_, '_>, employee: Id, date: NaiveDate) -> Result<i64> {
    let org = demo.org;
    let balance: VacationBalance = serde_json::from_value(demo.call(
        "payroll.vacationBalance.get",
        serde_json::to_value(BalanceOn {
            org,
            employee,
            date,
        })?,
    )?)?;
    Ok(balance.entitled - balance.used)
}

/// The parameters of `payroll.vacationBalance.get`.
#[derive(Serialize)]
struct BalanceOn {
    org: Id,
    employee: Id,
    date: NaiveDate,
}

/// The answer of `payroll.vacationBalance.get` (the days earned and used are read).
#[derive(Deserialize)]
struct VacationBalance {
    entitled: i64,
    used: i64,
}

/// The tax rows of `employee` in an accrual.
fn of_employee(doc: &Document, employee: Id) -> Result<Vec<WithheldRow>> {
    Ok(tax_rows(doc)?
        .into_iter()
        .filter(|r| r.employee.map(|e| e.id()) == Some(employee))
        .collect())
}

// ---- the acts -------------------------------------------------------------------------------

/// Posts the month's acts of the gig specialists and the contractors at the rate ± 10 %, to be paid
/// within five days.
fn acts(demo: &mut Demo<'_, '_>, state: &mut State, today: NaiveDate) -> Result<()> {
    let staff: Vec<VolStaff> = demo.vol()?;
    let mut rng = demo.rng("payroll.acts");
    let first = Period::of(today).first_day();
    let label = Period::of(today).label_ua();
    for s in staff
        .iter()
        .filter(|s| s.kind != StaffKind::Staff && s.dismissed.is_none() && s.hired < today)
    {
        let Some(contract) = demo.find_ref(&format!("contract.vol.{}", s.employee)) else {
            continue;
        };
        let amount = round_to(super::per_mille(s.salary, rng.range_u32(900, 1100)), 100);
        let work = if s.kind == StaffKind::Gig {
            format!("Розроблення програмного забезпечення за {label}")
        } else {
            format!("Дизайн інтерфейсів і технічна документація за {label}")
        };
        let from = first.max(s.hired);
        let act = crate::setup::demo::post_act(
            demo,
            contract,
            (from, today),
            &work,
            (amount.exact(), amount),
        )?;
        let date = today + Duration::days(rng.range(1, 5));
        state.due.push(Due {
            doc: act.id,
            date,
            less: Vec::new(),
            who: Who::default(),
        });
    }
    Ok(())
}

// ---- the payments ---------------------------------------------------------------------------

/// Returns the ПДФО and ВЗ that the monthly payroll adds to those of one employee's two accruals of
/// the month by taxing their sum together (a kopeck of rounding either way).
fn month_rounding(taxes: super::Taxes, a: &[WithheldRow], b: &[WithheldRow]) -> Result<Amount> {
    let sum = |of: fn(&WithheldRow) -> Amount| -> Amount {
        a.iter().chain(b).map(of).fold(Amount::ZERO, |s, x| s + x)
    };
    let base = sum(|r| r.accrued);
    let (pdfo, levy) = match taxes {
        super::Taxes::General => (18, 5),
        super::Taxes::DiiaCity => (5, 5),
    };
    let rate = |p: i64| base.percent(Percent::from_int(p), Rounding::Kopeck);
    let pdfo = rate(pdfo) - sum(|r| r.pdfo);
    let levy = rate(levy) - sum(|r| r.military_levy);
    // Counts only rounding: a larger difference comes from another rule (the benefit, the PSP) and
    // is left to the payroll.
    let kopeck = |d: Amount| {
        if d.abs() <= Amount::from_scaled(2) {
            d
        } else {
            Amount::ZERO
        }
    };
    // More tax: paid less today, the month's net is then paid off; less tax: the monthly payroll
    // pays the kopeck back with the wages of the month after.
    Ok((kopeck(pdfo) + kopeck(levy)).max_of(Amount::ZERO))
}

/// The slack of the taxes due with the payments of the volume parts: a kopeck per row and tax above
/// what the document withheld (`[{date, pdfo, levy}]`). The integrity rule attributes a month's tax
/// to its payments in proportion to the net, rounded per payment, so an interim payment can take a
/// kopeck more than its document withheld. The slack stays paid (a few kopecks of ПДФО and ВЗ paid
/// ahead on the active-passive 641 / 642). Taking it off the wages of the month after
/// ([`crate::setup::demo::take_slack`]) would leave those wages a kopeck short of their tax when
/// the rule had attributed the interim payment exactly (`payroll.payout_taxes_paid` on the full
/// databases). Nothing writes this key any more.
pub const SLACK: &str = "payroll.vol.slack";

/// Pays a document today by a payment «на підставі» it (the rows of `who`, less `less`), if the
/// money of the second account, or else of the current one, covers it. The withheld ПДФО and ВЗ
/// (and the slack) are due today. Returns `false` if the money does not cover it, and the payment
/// waits.
fn pay(
    demo: &mut Demo<'_, '_>,
    doc: Id,
    today: NaiveDate,
    less: &[(Id, Amount)],
    who: &Who,
) -> Result<bool> {
    let mut payment = demo.based_on(SalaryPayment::CODE, doc)?;
    let payments = SalaryPaymentTables::F.payments.name();
    let f = PaymentLine::F;
    if !who.is_all()
        && let Some(rows) = payment["tables"][payments].as_array_mut()
    {
        let mut kept = Vec::new();
        for r in std::mem::take(rows) {
            let employee = match r.as_object() {
                Some(o) => o.read(f.employee)?.map(|e| e.id()),
                None => None,
            };
            if employee.is_some_and(|e| who.pays(e)) {
                kept.push(r);
            }
        }
        *rows = kept;
    }
    let mut total = Amount::ZERO;
    for row in payment["tables"][payments]
        .as_array_mut()
        .into_iter()
        .flatten()
        .filter_map(Value::as_object_mut)
    {
        let employee = row.read(f.employee)?.map(|e| e.id());
        let mut amount = row.read_or_default(f.amount)?;
        if let Some((_, l)) = less.iter().find(|(e, _)| Some(*e) == employee) {
            amount -= *l;
            row.write(f.amount, amount);
        }
        total += amount;
    }
    if !total.is_positive() {
        return Ok(true);
    }
    let rows = payment["tables"][payments]
        .as_array()
        // saturate: a payment without the table has no rows
        .map_or(0, |rows| rows.iter().tally());
    let source = get_doc(demo, doc)?;
    let (pdfo, levy) = withheld(&source, who)?;
    let kopecks = Amount::from_scaled(rows);
    let slack = |tax: Amount| {
        if tax.is_positive() {
            kopecks
        } else {
            Amount::ZERO
        }
    };
    let (sp, sl) = (slack(pdfo), slack(levy));

    // Works out the ЄСВ of the payout before the money is spent (below).
    let diia = crate::setup::demo::diia_ahead_mark(demo);
    let ahead = crate::setup::demo::esv_ahead(demo, &source, &|e| who.pays(e))?
        .map(|(period, esv, minimum)| (period, esv + slack(esv) + minimum));

    // The payout is made only together with its taxes of the day (ПДФО, ВЗ: пп. 168.1.2 ПКУ; ЄСВ:
    // абз. 2 ч. 8 ст. 9 Закону № 2464-VI). The story pays the taxes left due later but dates the
    // payment today, so the account's money less the taxes left due by today (`Demo::money_on`)
    // must cover the payout and its taxes; otherwise the payout waits for money. Without this, the
    // sole proprietor's advance of 19.06.2026 would leave the account at −2 312,63 once the story
    // paid its taxes at the end of June.
    let esv = crate::setup::demo::esv_due(demo, today, ahead, Amount::ZERO)?;
    let needed = total + pdfo + sp + levy + sl + esv.max(Amount::ZERO);

    // Tries the volume layer's second account first and the current one when the second is short.
    // The current account holds the story's money, from which the story pays the rest of the wages
    // on the 5th (`mod-cash` `volume::free_money`: «the second account and the others belong to the
    // volume layer»; otherwise the sole proprietor's wages of 05.10.2026 would find it spent by the
    // advances). The taxes are paid from the same account.
    let mut accounts: Vec<Id> = demo.find_ref("bank.second").into_iter().collect();
    accounts.push(demo.r("bank.current")?);
    let mut chosen = None;
    for account in accounts {
        // The money less the taxes left due by today (`Demo::money_on`) and the later ЄСВ this
        // payout pays with itself.
        let later = crate::setup::demo::esv_later(demo, account, today)?;
        if demo.money_on(account)? - later >= needed {
            chosen = Some(account);
            break;
        }
    }
    let Some(bank) = chosen else {
        crate::setup::demo::restore_diia_ahead(demo, diia)?;
        return Ok(false);
    };
    payment["date"] = serde_json::to_value(today)?;
    crate::setup::demo::by_bank(&mut payment, Ref::new(bank));
    demo.post_json(payment)?;
    owe_withheld(demo, today, bank, pdfo + sp, levy + sl)?;

    // ЄСВ is paid with the payout (абз. 2 ч. 8 ст. 9 Закону № 2464-VI): what 651 holds (an act has
    // charged its own) and the ЄСВ of an order paid before the payroll of its month. The latter is
    // an estimate that the monthly payroll may exceed by a kopeck, since it splits the month's ЄСВ
    // between the payouts in proportion. It therefore carries a slack of a kopeck per row, like the
    // ПДФО and ВЗ: since the wages of the month before are paid on the 5th, nothing else on 651 is
    // left to cover it on a later day of the month (`payroll.payout_taxes_paid`). The minimum
    // contribution of a Дія Сіті specialist is exact and gets no slack.
    crate::setup::demo::owe_esv(demo, today, bank, ahead, Amount::ZERO).map(|()| true)
}

/// Returns the ПДФО and ВЗ for the rows of `who` in a paid document: from the taxes table of an
/// accrual, or from the header of an act.
fn withheld(doc: &Document, who: &Who) -> Result<(Amount, Amount)> {
    if !doc.rows(crate::payroll::calc::T_TAXES).is_empty() {
        return crate::setup::demo::withheld(doc, &|e| who.pays(e));
    }
    let f = GphActHeader::F;
    Ok((
        doc.header.read_or_default(f.pdfo)?,
        doc.header.read_or_default(f.military_levy)?,
    ))
}

fn pay_due(demo: &mut Demo<'_, '_>, state: &mut State, today: NaiveDate) -> Result<()> {
    let mut waiting = Vec::new();
    for due in std::mem::take(&mut state.due) {
        if due.date > today || !pay(demo, due.doc, today, &due.less, &due.who)? {
            waiting.push(due);
        }
    }
    state.due = waiting;
    Ok(())
}

/// The first month of the calendar, from the 5th: the salaries of the month before it (the
/// opening rows) with their ПДФО and ВЗ; ЄСВ by the profile's day.
fn opening_wages(
    demo: &mut Demo<'_, '_>,
    profile: &Profile,
    state: &mut State,
    today: NaiveDate,
) -> Result<()> {
    if state.opening_paid || demo.calendar_index() != 0 || today.day() < 5 {
        return Ok(());
    }
    let Some(opening) = demo.get(OPENING).cloned() else {
        state.opening_paid = true;
        return Ok(());
    };
    let opening: OpeningWages =
        serde_json::from_value(opening).map_err(|e| Error::internal(format!("{OPENING}: {e}")))?;
    let bank = demo.r("bank.current")?;
    let rows: Vec<(Id, Amount)> = opening.nets.iter().map(|n| (n.employee, n.net)).collect();
    let total = rows.iter().fold(Amount::ZERO, |sum, (_, net)| sum + *net);
    if demo.money_on(bank)? < total {
        return Ok(());
    }
    crate::setup::demo::post_opening_wages(
        demo,
        today,
        &format!(
            "Заробітна плата працівників за {}",
            opening.period.label_ua()
        ),
        bank,
        opening.period,
        &rows,
    )?;
    owe_withheld(demo, today, bank, opening.pdfo, opening.levy)?;
    let esv = opening.esv;
    if esv.is_positive() {
        let date = demo.day(profile.esv_day)?.max(today);
        let tax = tax(demo, Tax::ESV)?;
        demo.owe(TaxDue::new(date, bank, tax, esv)?);
    }
    state.opening_paid = true;
    Ok(())
}
