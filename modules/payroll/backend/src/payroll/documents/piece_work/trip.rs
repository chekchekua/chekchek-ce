//! The piece-rate work of a business trip.
//!
//! ч. 5 ст. 121 КЗпП: the work on a business trip is paid by the terms of the contract, not below
//! the average earnings. The terms of a piece worker are his orders, so an order names the trip it
//! was done on ([`super::WorkerLine::trip`]) and the days of the trip are paid by the orders. The
//! payroll adds only what the average has above them
//! ([`crate::payroll::documents::average_payment::payroll_rows_t`]). Orders without a trip are paid
//! next to the average, and the payroll warns ([`UnnamedTrip`]). A waybill paid by the rates of the
//! driver's card ([`super::measured`]) names no trip: one of a day of the trip is work on it.
//!
//! The days a worker without a salary worked by the orders of a trip are worked time, not an
//! absence: for the minimum wage, the indexation and the later averages ([`pay_absences`]).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kinds;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Kind, Ref};

use super::shop_days::Share;
use super::{PIECE_WORK_ORDER, WORKERS, measured};
use crate::domain::text::fmt_amount;
use crate::hr::{
    Absence, AbsenceKind, Absences, BUSINESS_TRIP, Employee, Timeline, business_trip_absences,
    split_by_month,
};
use crate::payroll::calc::{AccrualRow, Env};
use crate::payroll::extensions::output_rates;
use crate::payroll::model::catalogs::accrual_kind::{Method, kind_codes};
use crate::payroll::registers::payroll_accruals::employee_action_facts;
use crate::queries::page::posted_of_parties;

/// What the posted orders and the measured work of a trip pay, by the worker, the trip and the month
/// of the document.
#[derive(Debug, Default)]
pub(crate) struct TripOrders {
    sums: HashMap<(Ref<kinds::Employee>, AnyDocRef, Period), Amount>,
    /// The documents of the measured work.
    measured: BTreeSet<Id>,
}

impl TripOrders {
    /// The orders of `employees` (a bounded read, by the index of the parties) and their measured
    /// work on the days of the trips among `absences`.
    pub(crate) fn load<'a>(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: &Id,
        employees: &[Id],
        absences: impl IntoIterator<Item = &'a Absence>,
    ) -> Result<Self> {
        let mut out = TripOrders::default();
        for d in posted_of_parties(ctx, org, &[PIECE_WORK_ORDER], employees, None, None)? {
            for r in d.table_draft(WORKERS).strict()? {
                let (Some(employee), Some(trip), Some(amount)) = (r.employee, r.trip, r.amount)
                else {
                    continue;
                };
                *out.sums
                    .entry((employee, AnyDocRef(trip.id()), Period::of(d.date)))
                    .or_insert(Amount::ZERO) += amount;
            }
        }

        let mut trips: BTreeMap<Id, Vec<&Absence>> = BTreeMap::new();
        for a in absences {
            if a.kind == AbsenceKind::AveragePaid && employees.contains(&a.employee) {
                trips.entry(a.employee).or_default().push(a);
            }
        }
        for (employee, trips) in trips {
            out.add_measured(ctx, org, Ref::new(employee), &trips)?;
        }
        Ok(out)
    }

    /// Adds the pay by the documents of the days of `trips`, at the rates of the card of `employee`
    /// ([`super::measured`]): the same sums as in the payroll of their month.
    fn add_measured(
        &mut self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: &Id,
        employee: Ref<kinds::Employee>,
        trips: &[&Absence],
    ) -> Result<()> {
        let card = ctx.catalog_item_of(kinds::Employee::CODE, &employee.id())?;
        let rates = output_rates::of_card(&card)?;
        if rates.is_empty() {
            return Ok(());
        }

        let mut months: BTreeSet<Period> = BTreeSet::new();
        let mut days: Vec<&Absence> = Vec::new();
        for a in trips {
            if ctx.document(&a.doc)?.doc_type == BUSINESS_TRIP {
                months.extend(split_by_month(a.from, a.to).into_iter().map(|(p, ..)| p));
                days.push(a);
            }
        }
        for p in months {
            let works = measured::works_of_month(ctx, org, p, p.last_day())?;
            let his = |work: &_, _| Ok(measured::is_of(work, employee).then_some(Share::Whole));
            for paid in measured::paid(&works, &rates, false, his)? {
                let day = paid.document.date;
                let Some(trip) = days.iter().find(|a| a.from <= day && day <= a.to) else {
                    continue;
                };
                *self
                    .sums
                    .entry((employee, AnyDocRef(trip.doc), p))
                    .or_insert(Amount::ZERO) += paid.amount;
                self.measured.insert(paid.document.id);
            }
        }
        Ok(())
    }

    /// The pay of `employee` by the orders of `trip` dated in month `p`; `None` without an order.
    pub(crate) fn of(
        &self,
        employee: Ref<kinds::Employee>,
        trip: AnyDocRef,
        p: Period,
    ) -> Option<Amount> {
        self.sums.get(&(employee, trip, p)).copied()
    }

    fn names(&self, employee: Ref<kinds::Employee>, trip: AnyDocRef) -> bool {
        self.sums
            .keys()
            .any(|(e, t, _)| *e == employee && *t == trip)
    }
}

/// The absences of `employees` as the pay reads them: the posted ones without the days of a trip
/// that a worker without a salary worked by its orders. These trips stay whole in
/// [`Absences::worked_trips`].
pub(crate) fn pay_absences(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    employees: &[Id],
    exclude: Option<AnyDocRef>,
) -> Result<Absences> {
    let mut all = Absences::load_of(ctx, org, employees, exclude)?;
    let orders = TripOrders::load(ctx, org, employees, &all.list)?;
    if orders.sums.is_empty() {
        return Ok(all);
    }

    for a in std::mem::take(&mut all.list) {
        let (employee, trip) = (Ref::new(a.employee), AnyDocRef(a.doc));
        if !orders.names(employee, trip) {
            all.list.push(a);
            continue;
        }
        let timeline = Timeline::load(ctx, org, &Employee::load(ctx, &a.employee)?)?;
        let mut absent = Vec::new();
        let mut worked = false;
        for (p, from, to) in split_by_month(a.from, a.to) {
            let by_piece = orders.of(employee, trip, p).is_some()
                && !timeline
                    .clip(from, to)
                    .iter()
                    .any(|(_, _, terms)| terms.salary.is_positive());
            worked |= by_piece;
            if !by_piece {
                let mut part = a.clone();
                (part.from, part.to) = (from, to);
                absent.push(part);
            }
        }
        if worked {
            all.list.extend(absent);
            all.worked_trips.push(a);
        } else {
            all.list.push(a);
        }
    }
    Ok(all)
}

/// The working days of month `p` on the trips worked by the orders: a timesheet marks them ВД, so
/// its worked days are without them.
pub(crate) fn worked_trip_days(
    env: &Env<'_>,
    emp: &Employee,
    tl: &Timeline,
    p: Period,
) -> Result<u32> {
    let absences = env.absences(&emp.id)?;
    if absences.worked_trips.is_empty() {
        return Ok(0);
    }
    let orders = TripOrders::load(env.ctx, &env.org, &[emp.id], &absences.worked_trips)?;
    let schedules = env.schedules(&emp.id)?;
    let mut days = 0;
    for a in &absences.worked_trips {
        if orders.of(emp.reference(), AnyDocRef(a.doc), p).is_none() {
            continue;
        }
        let (from, to) = (a.from.max(p.first_day()), a.to.min(p.last_day()));
        if from <= to {
            days += schedules.pay_days(&env.cal, emp, tl, from, to);
        }
    }
    Ok(days)
}

/// The trips the posted `orders` name: they are paid by these orders.
pub(crate) fn trips_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    sources: &BTreeSet<Id>,
) -> Result<BTreeSet<Id>> {
    let mut out = BTreeSet::new();
    for id in sources {
        let Some(d) = ctx
            .document_opt(id)?
            .filter(|d| d.doc_type == PIECE_WORK_ORDER)
        else {
            continue;
        };
        let rows = d.table_draft(WORKERS).strict()?;
        out.extend(rows.iter().filter_map(|r| r.trip.map(|t| t.id())));
    }
    Ok(out)
}

/// Whether the business trip `trip` is paid by the measured work of its days: one of its documents is
/// among the `sources` of the posted payrolls.
pub(crate) fn is_paid_by_measures(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: Ref<kinds::Organization>,
    trip: &Id,
    sources: &BTreeSet<Id>,
) -> Result<bool> {
    let doc = ctx.document(trip)?;
    if doc.doc_type != BUSINESS_TRIP {
        return Ok(false);
    }

    let mut work = TripOrders::default();
    for a in business_trip_absences(&doc)? {
        work.add_measured(ctx, &org.id(), Ref::new(a.employee), &[&a])?;
    }
    Ok(!work.measured.is_disjoint(sources))
}

/// The pay of a trip by the average next to the piece-rate orders of the same month: the orders do
/// not name the trip, or they were posted after the payroll that paid it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UnnamedTrip {
    name: String,
    month: Period,
    /// The first row of the orders in the document.
    pub row: usize,
    numbers: Vec<String>,
    orders: Amount,
    average: Amount,
    /// The orders name the trip: they came after its payroll.
    late: bool,
    /// There is a document of the measured work among the orders.
    is_measured: bool,
}

/// The orders of a worker for a month in the rows of a payroll.
#[derive(Default)]
struct OrdersOfMonth {
    row: usize,
    numbers: Vec<String>,
    sum: Amount,
    is_measured: bool,
}

impl UnnamedTrip {
    /// The cases among `rows` (with their numbers in the table) of the payroll `doc` of `p`.
    pub(crate) fn of(
        env: &Env<'_>,
        rows: &[(usize, AccrualRow)],
        p: Period,
        doc: AnyDocRef,
    ) -> Result<Vec<Self>> {
        let average = env.kinds.by_code(kind_codes::BUSINESS_TRIP_AVG)?.id;
        let mut out = Vec::new();
        for ((employee, month, late), of_month) in orders_by_month(env, rows)? {
            // The payroll of the month compares the orders that name the trip itself.
            if late && month == p {
                continue;
            }
            let emp = Employee::load(env.ctx, &employee)?;
            let absences = env.absences(&employee)?;
            let compared = TripOrders::load(
                env.ctx,
                &env.org,
                &[employee],
                absences.list.iter().chain(&absences.worked_trips),
            )?;
            // The average of a trip that its orders were compared with is not next to other orders.
            let counts = |trip: Id| {
                late || compared
                    .of(Ref::new(employee), AnyDocRef(trip), month)
                    .is_none()
            };

            let mut paid: Amount = rows
                .iter()
                .map(|(_, r)| r)
                .filter(|r| (r.employee, r.action, r.kind) == (employee, month, average))
                .filter(|r| r.source.is_none_or(counts))
                .map(|r| r.amount)
                .sum();
            if month < p && has_trip(env, &emp, month, counts)? {
                paid += paid_before(env, &emp, (month, average), doc)?;
            }
            if paid.is_positive() && of_month.sum.is_positive() {
                out.push(UnnamedTrip {
                    name: emp.name.clone(),
                    month,
                    row: of_month.row,
                    numbers: of_month.numbers,
                    orders: of_month.sum,
                    average: paid,
                    late,
                    is_measured: of_month.is_measured,
                });
            }
        }
        Ok(out)
    }

    /// The text of the notice: both sums and what the accountant does.
    pub(crate) fn text(&self) -> String {
        let (name, month) = (&self.name, self.month.label_ua());
        let numbers = self.numbers.join(", ");
        let (orders, average) = (fmt_amount(self.orders), fmt_amount(self.average));
        if self.late {
            let document = if self.is_measured {
                "документ про роботу у відрядженні"
            } else {
                "наряд відрядження"
            };
            return format!(
                "{name}: {document} (№ {numbers}) проведено після розрахунку зарплати за {month}. За ним нараховано {orders}, а за дні відрядження вже нараховано середній заробіток {average}. Належить більша з двох сум (ч. 5 ст. 121 КЗпП), тож зайве — до {}. Програма сама нічого не утримує (ст. 127 КЗпП): розрахуйте зарплату за {month} ще раз або за згодою працівника додайте від'ємний рядок",
                fmt_amount(self.orders.min_of(self.average)),
            );
        }
        format!(
            "{name}: за {month} нараховано наряди {orders} (№ {numbers}) і середній заробіток за дні відрядження {average}. Якщо роботу за нарядом виконано у відрядженні, належить більша з двох сум, а не обидві (ч. 5 ст. 121 КЗпП): відкрийте наряд, у таблиці «Виконавці» вкажіть «Відрядження» і заповніть зарплату знову",
        )
    }
}

/// The orders among the rows, by the worker, the month and whether they name a trip of his.
fn orders_by_month(
    env: &Env<'_>,
    rows: &[(usize, AccrualRow)],
) -> Result<BTreeMap<(Id, Period, bool), OrdersOfMonth>> {
    let mut out: BTreeMap<(Id, Period, bool), OrdersOfMonth> = BTreeMap::new();
    for (i, r) in rows {
        let piece = env.kinds.require(&r.kind)?.method == Method::PieceWork;
        let Some(source) = r.source.filter(|_| piece) else {
            continue;
        };
        let order = env.ctx.document(&source)?;
        let is_measured = order.doc_type != PIECE_WORK_ORDER;
        // The measured work outside the days of a trip is not next to its average.
        if is_measured && !is_on_trip(env, &r.employee, order.date)? {
            continue;
        }
        let named = is_measured
            || order
                .table_draft(WORKERS)
                .strict()?
                .iter()
                .any(|w| w.employee.is_some_and(|e| e.id() == r.employee) && w.trip.is_some());
        let of_month = out
            .entry((r.employee, r.action, named))
            .or_insert_with(|| OrdersOfMonth {
                row: *i,
                ..Default::default()
            });
        of_month.numbers.push(order.number.clone());
        of_month.sum += r.amount;
        of_month.is_measured |= is_measured;
    }
    Ok(out)
}

/// Whether `day` is a day of an absence of the employee paid by the average, as a trip is.
fn is_on_trip(env: &Env<'_>, employee: &Id, day: Date) -> Result<bool> {
    let absences = env.absences(employee)?;
    let on_trip = absences
        .list
        .iter()
        .chain(&absences.worked_trips)
        .any(|a| a.kind == AbsenceKind::AveragePaid && a.from <= day && day <= a.to);
    Ok(on_trip)
}

/// Whether a document paid by the average that `counts` has days of the month.
fn has_trip(
    env: &Env<'_>,
    emp: &Employee,
    month: Period,
    counts: impl Fn(Id) -> bool,
) -> Result<bool> {
    let absences = env.absences(&emp.id)?;
    Ok(absences
        .of(&emp.id)
        .chain(&absences.worked_trips)
        .filter(|a| a.paid_by_average_100())
        .any(|a| a.from <= month.last_day() && month.first_day() <= a.to && counts(a.doc)))
}

/// What the other documents accrued by the average for the trips of a past month.
fn paid_before(
    env: &Env<'_>,
    emp: &Employee,
    (month, average): (Period, Id),
    doc: AnyDocRef,
) -> Result<Amount> {
    let bound = MomentBound::end_of_day(dates::OPEN_END);
    let facts = employee_action_facts(
        env.ctx,
        &env.org,
        emp.reference(),
        month,
        &[average],
        bound,
        Some(doc),
    )?;
    Ok(facts.iter().map(|f| f.amount).sum())
}
