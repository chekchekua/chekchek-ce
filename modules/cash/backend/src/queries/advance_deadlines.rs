//! Deadlines and coverage of the advances to accountable persons: one computation shared by the
//! rule `cash.accountable_overdue_is_income` (its closing check), the port
//! `module_sdk_ledger::ports::AccountableDeadlines` (the reserve for doubtful debts on 372) and the
//! indicator «Підзвітні суми без звіту» ([`crate::queries::accountable`]).
//!
//! **Basis** (the rule's documentation has the quotes): ПКУ пп. 170.9.3, 170.9.4 (from 01.04.2023,
//! to the end of the month after the month the trip or the action ends, norm [`REPORT_MONTHS`]);
//! before that date пп. 170.9.2 (the 5th banking day after the end, norm [`REPORT_BANKING_DAYS`];
//! the card terms of пп. 170.9.3 «а», «б» are [`CardTerms`]); Положення НБУ № 148 розд. II п. 19
//! (cash for the economic needs for at most 2 working days, norm [`ISSUE_DAYS`]).
//!
//! The norms come from a [`NormSource`]. The rule reads them through the check, which records a
//! date without a term as the finding «норму … на … не задано» about the advance's document, and
//! judges the other advances. The port and the indicator read them from the database and return the
//! error «Норму … не задано» ([`NormOn::required`]).

use module_sdk_ledger::kernel;
use module_sdk_ledger::tax_profile::AccountingFloors;
use module_sdk_ledger::typed::Ref;
use std::collections::{BTreeMap, HashMap};

use module_sdk_ledger::accountable::AccountableRecord;
use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::invariants::Event;
use module_sdk_ledger::norms::{NormOn, NormSource};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, RegisterRecord, TypedRow};

use crate::documents::advance_report::card_terms::CardTerms;
use crate::documents::advance_report::model::{AdvanceReportHeader, AdvanceReportKind};
use crate::setup::norms::{
    ISSUE_DAYS, REPORT_BANKING_DAYS, REPORT_CARD_CASH_BANKING_DAYS,
    REPORT_CARD_EXTENSION_MAX_BANKING_DAYS, REPORT_CARD_PAYMENT_BANKING_DAYS, REPORT_MONTHS,
};

/// The core register of the accountable persons (`module_sdk_ledger::accountable`).
const ACCOUNTABLE: &str = module_sdk_ledger::accountable::REGISTER;

/// The documents that open the accounting: their advances have no known date of issue.
const OPENING: &str = "opening_balance";

/// The deadline norms (those the rule declares it reads).
pub(crate) const NORMS: [&str; 6] = [
    REPORT_MONTHS.code(),
    REPORT_BANKING_DAYS.code(),
    ISSUE_DAYS.code(),
    REPORT_CARD_CASH_BANKING_DAYS.code(),
    REPORT_CARD_PAYMENT_BANKING_DAYS.code(),
    REPORT_CARD_EXTENSION_MAX_BANKING_DAYS.code(),
];

/// The `n`-th working day counting `from` itself when it is a working day.
fn nth_working_day_from(cal: &NormCalendar, from: Date, n: u32) -> Date {
    let mut d = from;
    let mut k = u32::from(cal.is_working_day(d));
    while k < n {
        d = kernel::dates::next_day(d);
        if cal.is_working_day(d) {
            k += 1;
        }
    }
    d
}

/// The `n`-th working (banking) day after `day`.
fn nth_working_day_after(cal: &NormCalendar, day: Date, n: u32) -> Date {
    let mut d = day;
    let mut k = 0;
    while k < n {
        d = kernel::dates::next_day(d);
        if cal.is_working_day(d) {
            k += 1;
        }
    }
    d
}

/// One advance of a person, with its deadline and the part covered by the deadline.
#[derive(Debug, Clone)]
pub(crate) struct Advance {
    pub event: Event,
    /// The accountable person (the subconto of 372).
    pub employee: Id,
    /// The deadline by the term in force on the day the action ends, or the gap of the term on that
    /// day (the advance then cannot be judged).
    pub deadline: NormOn<Date>,
    /// What covered the advance by its deadline (nothing if it has no deadline).
    pub covered: Amount,
    /// What is still uncovered at the end of the check, counting covers both before and after the
    /// deadline: the person's debt on 372 for this advance.
    pub outstanding: Amount,
}

/// A trip of a posted advance report: its end (`tripTo`) and the card terms of the report
/// ([`CardTerms`]).
#[derive(Debug, Clone, Copy)]
struct Trip {
    end: Date,
    card: CardTerms,
}

/// Trips of the posted trip advance reports, read by the recorder of a cover, each once: a bounded
/// read of that document, not of every advance report of the organization.
#[derive(Default)]
struct Trips(HashMap<Id, Option<Trip>>);

impl Trips {
    /// The trip of the advance report `recorder`; `None` if it is another document or has no trip.
    fn of(&mut self, read: &ReadCtx<'_>, recorder: Id) -> Result<Option<Trip>> {
        if let Some(t) = self.0.get(&recorder) {
            return Ok(*t);
        }
        let trip = match read.document_opt(&recorder)? {
            Some(d)
                if d.doc_type == AdvanceReportKind::CODE
                    && d.status == DocStatus::Posted
                    && !d.deletion_mark =>
            {
                match d.header.read(AdvanceReportHeader::F.trip_to)? {
                    Some(end) => Some(Trip {
                        end,
                        card: CardTerms::of(&d)?,
                    }),
                    None => None,
                }
            }
            _ => None,
        };
        self.0.insert(recorder, trip);
        Ok(trip)
    }
}

/// The term of the report in force on the day the trip or the action ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Term {
    /// To the end of the `n`-th month after the month of the end (ПКУ пп. 170.9.3, from
    /// 01.04.2023).
    MonthsAfter(u32),
    /// To the end of the `n`-th banking day after the day of the end (ПКУ пп. 170.9.2 before
    /// 01.04.2023).
    BankingDays(u32),
}

impl Term {
    /// The term in force on `end`: the term in months when it is in force, otherwise the term in
    /// banking days. Each norm is «не діє» outside its span: the banking days of пп. 170.9.2 ПКУ
    /// apply from 01.01.2011 (the first redaction) to 31.03.2023, the month of пп. 170.9.3 ПКУ
    /// (Закон № 2888-IX) from 01.04.2023. If neither is in force on a date before the floor of the
    /// accounting (01.01.2011), it is an error that names the floor. On or after the floor the
    /// built-in versions cover every day, so a hole comes from the accountant's own data (a
    /// database version cut short). The result is then the gap of the term that the law gives that
    /// day: the months term if one of its versions in force has started by then, otherwise the
    /// banking days term. It is never a term taken from the code.
    fn on<S: NormSource + ?Sized>(src: &S, end: Date) -> Result<NormOn<Term>> {
        if let NormOn::InForce(n) = src.norm_on(REPORT_MONTHS, end)? {
            return Ok(NormOn::InForce(n.map(Term::MonthsAfter)));
        }
        if let NormOn::InForce(n) = src.norm_on(REPORT_BANKING_DAYS, end)? {
            return Ok(NormOn::InForce(n.map(Term::BankingDays)));
        }
        let floor = AccountingFloors::load(src.reads())?.general;
        if end < floor {
            return Err(Error::validation(format!(
                "Строк звіту про кошти під звіт на {} програма не визначає: дата раніша за нижню межу обліку {}",
                kernel::format_date_ua(end),
                kernel::format_date_ua(floor)
            )));
        }
        let months_started = REPORT_MONTHS
            .versions(src.reads())?
            .iter()
            .any(|v| !v.withdrawn && v.status.applies() && v.valid_from <= end);
        let def = if months_started {
            REPORT_MONTHS.def()
        } else {
            REPORT_BANKING_DAYS.def()
        };
        // A norm «не діє» read as «не задано»: the check records the finding Т11.
        let gap = module_sdk_ledger::norms::NormGap {
            code: def.code,
            label: def.label,
            date: end,
        };
        src.note_gap(gap, None);
        Ok(NormOn::Unset(gap))
    }

    /// The deadline for an action that ends on `end`; a term of months beyond any calendar is an
    /// error of the norm, not a month.
    fn deadline(self, cal: &NormCalendar, end: Date) -> Result<Date> {
        Ok(match self {
            Term::MonthsAfter(n) => {
                let months = i32::try_from(n).map_err(|_| {
                    Error::internal(format!(
                        "Норма «{}» має значення {n} місяців — поза календарем",
                        REPORT_MONTHS.code()
                    ))
                })?;
                Period::of(end).add_months(months).last_day()
            }
            Term::BankingDays(n) => nth_working_day_after(cal, end, n),
        })
    }
}

/// The deadline of an advance of `date`, by the term in force on the day the action ends. The
/// action ends with the trip (`trip`, the trip report that covers the advance), or otherwise when
/// the term of an advance for the economic needs runs out (Положення НБУ № 148 п. 19). Before
/// 01.04.2023 the banking days of a trip are those of its card terms when the report has them (ПКУ
/// пп. 170.9.3 «а», «б» в ред. Закону № 71-VIII: 3 days for the cash received with a card, up to 20
/// days when the employer extends the term). Working days come from the core's production calendar
/// `cal`.
fn deadline_of<S: NormSource + ?Sized>(
    src: &S,
    cal: &NormCalendar,
    date: Date,
    trip: Option<Trip>,
) -> Result<NormOn<Date>> {
    let end = match trip {
        Some(t) => t.end.max(date),
        None => match src.norm_on(ISSUE_DAYS, date)?.split() {
            Ok(days) => nth_working_day_from(cal, date, days.into_value()),
            Err(gap) => return Ok(gap),
        },
    };
    let term = match Term::on(src, end)?.split() {
        Ok(term) => term,
        Err(gap) => return Ok(gap),
    };
    let card = match (*term.value(), trip) {
        (Term::BankingDays(_), Some(t)) => match t.card.banking_days(src, end)?.split() {
            Ok(days) => days.into_value(),
            Err(gap) => return Ok(gap),
        },
        _ => None,
    };
    // The banking days of the card terms of the report, when it has them, replace the term.
    let applied = match card {
        Some(days) => Term::BankingDays(days),
        None => *term.value(),
    };
    let deadline = applied.deadline(cal, end)?;
    Ok(NormOn::InForce(term.map(|_| deadline)))
}

/// An advance not yet covered: its slot in the result (none for an opening balance), its date and
/// document, the remaining amount, and the deadline once the first cover has fixed it (by its trip
/// if that cover is a trip report).
struct Open {
    slot: Option<usize>,
    date: Date,
    document: Id,
    remaining: Amount,
    deadline: Option<NormOn<Date>>,
}

/// The key of an advance among the findings: its document, the person and the line of the
/// movement.
#[derive(serde::Serialize)]
struct AdvanceKey {
    advance: Id,
    employee: Id,
    line: i64,
}

/// The deadline of an open advance: a gap is about the document of the advance; an advance of
/// the opening balances is not judged, so its gap is not one.
fn deadline_of_open<S: NormSource + ?Sized>(
    read: &ReadCtx<'_>,
    norms: &S,
    cal: &NormCalendar,
    o: &Open,
    trip: Option<Trip>,
) -> Result<NormOn<Date>> {
    match o.slot {
        Some(_) => deadline_of(&norms.about(o.document), cal, o.date, trip),
        None => deadline_of(read, cal, o.date, trip),
    }
}

/// Every advance of `org` issued up to `to`, with its deadline and coverage; the deadline norms are
/// read from `norms`.
pub(crate) fn compute<S: NormSource + ?Sized>(
    read: &ReadCtx<'_>,
    norms: &S,
    org: &Id,
    to: Option<Date>,
) -> Result<Vec<Advance>> {
    let mut q = MovementQuery::new(ACCOUNTABLE, *org);
    if let Some(t) = to {
        q = q.through(MomentBound::end_of_day(t));
    }
    let mut by_person: BTreeMap<Id, Vec<StoredMovement>> = BTreeMap::new();
    for m in read.movements(&q)? {
        if let Some(e) = employee_of(&m)? {
            by_person.entry(e).or_default().push(m);
        }
    }
    walk(read, norms, by_person)
}

/// The movements of the persons whose advances the indicator may show on `date`, each person's
/// starting from the last moment, no later than the end of the closed months, at which their
/// balance was zero. `None` if the folds cannot tell; the walk then reads every movement
/// ([`compute`]).
///
/// **Why the result is the same.** At a moment when the balance of a person is zero, the walk has
/// nothing left for that person: an advance takes the overspending first, and overspending only
/// grows while no advance is open, so the open advances less the overspending equal the balance,
/// and both are empty. An earlier advance of the person is covered by then. The indicator shows it
/// only if a cover came after its deadline and the month of the first day after the deadline is not
/// closed (`crate::queries::accountable`), and that month is not later than the month of the
/// moment. So when the moment is at the end of a month among the closed months from the start of
/// the accounting (`closed`), nothing that the walk leaves out would be shown. The persons are
/// those with a balance now ([`module_sdk_ledger::accountable::open_balances`]) and those with
/// movements after the closed months; all others have a zero balance at the end of the closed
/// months and nothing after it.
fn indicator_movements(
    read: &ReadCtx<'_>,
    org: &Id,
    date: Date,
    closed: &std::collections::BTreeSet<Period>,
) -> Result<Option<BTreeMap<Id, Vec<StoredMovement>>>> {
    let open = module_sdk_ledger::accountable::open_balances(read, org)?;
    let Some(start) = module_sdk_ledger::closing::accounting_start(read, org)? else {
        return Ok(None);
    };
    // The last month of the closed months from the start of the accounting, before the month of the
    // date.
    let (mut last, mut p) = (None, Period::of(start));
    while p < Period::of(date) && closed.contains(&p) {
        last = Some(p);
        p = p.next();
    }
    let Some(last) = last else {
        return Ok(None);
    };
    let end = MomentBound::end_of_day(last.last_day());
    let through = MomentBound::end_of_day(date);
    // Reads the movements after the closed months, on all dates: the balance at the end of those
    // months is the current balance less these movements.
    let mut after: BTreeMap<Id, Vec<StoredMovement>> = BTreeMap::new();
    for m in read.movements(&MovementQuery::new(ACCOUNTABLE, *org).after(end))? {
        if let Some(e) = employee_of(&m)? {
            after.entry(e).or_default().push(m);
        }
    }
    let mut balance: BTreeMap<Id, Amount> = open.into_iter().collect();
    for p in after.keys() {
        balance.entry(*p).or_default();
    }
    let mut out = BTreeMap::new();
    for (person, now) in balance {
        // saturate: a person with no movement after the closed months has none to subtract
        let moves = after.remove(&person).unwrap_or_default();
        let mut at_end = now;
        for m in &moves {
            let a = AccountableRecord::from_movement(m)?.amount;
            at_end -= if m.sign > 0 { a } else { -a };
        }
        let movements = if at_end.is_zero() {
            moves
                .into_iter()
                .filter(|m| through.includes(m.moment))
                .collect()
        } else {
            // Steps back month by month through the person's history to the end of the last month
            // with a zero balance.
            let mut b = at_end;
            let mut zero: Option<Period> = None;
            module_sdk_ledger::accountable::months_back(
                read,
                org,
                Ref::new(person),
                last,
                |p, net| {
                    b -= net;
                    if b.is_zero() {
                        zero = Some(p.prev());
                        return Ok(false);
                    }
                    Ok(true)
                },
            )?;
            let from = zero.map(|z| MomentBound::end_of_day(z.last_day()));
            read.key_movements(ACCOUNTABLE, org, &RegKey::of(person), from, Some(through))?
        };
        if !movements.is_empty() {
            out.insert(person, movements);
        }
    }
    Ok(Some(out))
}

/// Walks each person's advances through their movements, oldest first.
fn walk<S: NormSource + ?Sized>(
    read: &ReadCtx<'_>,
    norms: &S,
    by_person: BTreeMap<Id, Vec<StoredMovement>>,
) -> Result<Vec<Advance>> {
    let mut walk = Walk {
        read,
        norms,
        cal: NormCalendar::load(read)?,
        names: read.names(),
        trips: Trips::default(),
        found: Vec::new(),
    };
    for (person, movements) in by_person {
        let mut account = Account::default();
        for m in &movements {
            if m.sign > 0 {
                walk.advance(person, &mut account, m)?;
            } else {
                walk.cover(&mut account, m)?;
            }
        }
    }
    walk.finish()
}

/// What a person holds at a moment of the walk: never both an open advance and an overspending.
#[derive(Default)]
struct Account {
    /// The advances not covered yet, the oldest first.
    open: Vec<Open>,
    /// What the person spent beyond the advances.
    surplus: Amount,
}

struct Walk<'a, S: NormSource + ?Sized> {
    read: &'a ReadCtx<'a>,
    norms: &'a S,
    cal: NormCalendar,
    names: module_sdk_ledger::Names<'a>,
    trips: Trips,
    found: Vec<Pending>,
}

impl<S: NormSource + ?Sized> Walk<'_, S> {
    /// An advance first reimburses what the person spent beyond the earlier advances; the rest is
    /// open. An opening balance is covered in its turn but is not an advance of the result.
    fn advance(&mut self, person: Id, account: &mut Account, m: &StoredMovement) -> Result<()> {
        let amount = AccountableRecord::from_movement(m)?.amount;
        let date = m.moment.date;
        let reimbursed = account.surplus.min_of(amount);
        account.surplus -= reimbursed;
        let rest = amount - reimbursed;
        if !rest.is_positive() {
            return Ok(());
        }

        let opening = self
            .read
            .document_opt(&m.recorder_id)?
            .is_none_or(|d| d.doc_type == OPENING);
        let slot = if opening {
            None
        } else {
            let event = self.event(person, m, rest)?;
            self.found.push(Pending {
                event,
                employee: person,
                deadline: None,
                covered: Amount::ZERO,
                outstanding: rest,
            });
            Some(self.found.len() - 1)
        };
        account.open.push(Open {
            slot,
            date,
            document: m.recorder_id,
            remaining: rest,
            deadline: None,
        });
        Ok(())
    }

    fn event(&self, person: Id, m: &StoredMovement, rest: Amount) -> Result<Event> {
        let date = m.moment.date;
        let title = match self.read.document_title(&m.recorder_id)? {
            Some(title) => title,
            None => kernel::format_date_ua(date),
        };
        Ok(Event {
            key: serde_json::to_value(AdvanceKey {
                advance: m.recorder_id,
                employee: person,
                line: m.line_no,
            })?,
            date,
            document: Some(m.recorder_id),
            amount: kernel::Exact::new(rest.decimal()),
            label: format!(
                "{title}: аванс {} особі {}",
                module_sdk_ledger::format::money(rest),
                self.names.get(&person.to_string())
            ),
            deadline: None,
        })
    }

    /// A report or a return covers the oldest advance first; the first cover of an advance fixes
    /// its deadline.
    fn cover(&mut self, account: &mut Account, m: &StoredMovement) -> Result<()> {
        let mut rest = AccountableRecord::from_movement(m)?.amount;
        let date = m.moment.date;
        let trip = self.trips.of(self.read, m.recorder_id)?;
        for open in &mut account.open {
            if !rest.is_positive() {
                break;
            }
            let take = rest.min_of(open.remaining);
            open.remaining -= take;
            rest -= take;
            let deadline = match &open.deadline {
                Some(deadline) => deadline.clone(),
                None => {
                    let deadline = deadline_of_open(self.read, self.norms, &self.cal, open, trip)?;
                    open.deadline = Some(deadline.clone());
                    deadline
                }
            };
            if let Some(found) = open.slot.and_then(|slot| self.found.get_mut(slot)) {
                found.outstanding -= take;
                if let NormOn::InForce(day) = &deadline
                    && date <= *day.value()
                {
                    found.covered += take;
                }
                found.deadline = Some(deadline);
            }
        }
        account.open.retain(|o| o.remaining.is_positive());
        account.surplus += rest;
        Ok(())
    }

    /// Advances whose deadline no cover has fixed get the deadline of an advance for the economic
    /// needs.
    fn finish(self) -> Result<Vec<Advance>> {
        let Walk {
            read,
            norms,
            cal,
            found,
            ..
        } = self;
        found
            .into_iter()
            .map(|p| {
                let deadline = match (p.deadline, p.event.document) {
                    (Some(d), _) => d,
                    (None, Some(doc)) => deadline_of(&norms.about(doc), &cal, p.event.date, None)?,
                    (None, None) => deadline_of(read, &cal, p.event.date, None)?,
                };
                let mut event = p.event;
                event.deadline = match &deadline {
                    NormOn::InForce(d) => Some(*d.value()),
                    NormOn::Unset(_) | NormOn::NotInForce(_) => None,
                };
                Ok(Advance {
                    event,
                    employee: p.employee,
                    deadline,
                    covered: p.covered,
                    outstanding: p.outstanding,
                })
            })
            .collect()
    }
}

/// An advance while its covers are read: the deadline once the first cover fixed it.
struct Pending {
    event: Event,
    employee: Id,
    deadline: Option<NormOn<Date>>,
    covered: Amount,
    outstanding: Amount,
}

/// The deadline of every advance of `org` issued up to `to`, for the port
/// `module_sdk_ledger::ports::AccountableDeadlines` (the reserve for doubtful debts on 372). These
/// are the same deadlines the rule judges; a date without a term is the error «Норму … не задано».
pub(crate) fn deadlines(
    read: &ReadCtx<'_>,
    org: &Id,
    to: Date,
) -> Result<Vec<module_sdk_ledger::ports::AdvanceDeadline>> {
    compute(read, read, org, Some(to))?
        .into_iter()
        .map(|a| {
            Ok(module_sdk_ledger::ports::AdvanceDeadline {
                employee: a.employee,
                issued: a.event.date,
                deadline: a.deadline.required()?.into_value(),
            })
        })
        .collect()
}

/// An advance of `org` issued up to `date`, with what is not covered of it. If the deadline has
/// passed, this is the part not covered by an advance report or a return by the deadline; otherwise
/// it is the part not covered yet (every cover up to `date` is before the deadline). It also holds
/// what is still not covered on `date`, counting the covers after the deadline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AdvanceState {
    pub employee: Id,
    /// The document that issued it.
    pub document: Option<Id>,
    pub issued: Date,
    pub amount: Amount,
    pub uncovered: Amount,
    /// Not covered on `date` by any cover, including those after the deadline: the person's debt on
    /// 372 for this advance.
    pub outstanding: Amount,
    pub deadline: Date,
}

/// Every advance of `org` issued up to `date` with its deadline and uncovered part, except the
/// opening balances, whose date of issue is unknown. These are the same advances, deadlines and
/// covers the rule judges at the closing ([`compute`]); a date without a term is the error «Норму …
/// не задано».
///
/// `closed` holds the closed months of the organization: the walk starts at a person's last zero
/// balance within them ([`indicator_movements`]). With `None` it starts from the first movement.
pub(crate) fn advance_states(
    read: &ReadCtx<'_>,
    org: &Id,
    date: Date,
    closed: Option<&std::collections::BTreeSet<Period>>,
) -> Result<Vec<AdvanceState>> {
    let from_zero = match closed {
        Some(closed) => indicator_movements(read, org, date, closed)?,
        None => None,
    };
    let advances = match from_zero {
        Some(by_person) => walk(read, read, by_person)?,
        None => compute(read, read, org, Some(date))?,
    };
    advances
        .into_iter()
        .map(|a| {
            Ok(AdvanceState {
                employee: a.employee,
                document: a.event.document,
                issued: a.event.date,
                amount: Amount::new(a.event.amount.decimal()),
                uncovered: Amount::new(a.event.amount.decimal() - a.covered.decimal()),
                outstanding: a.outstanding,
                deadline: a.deadline.required()?.into_value(),
            })
        })
        .collect()
}

/// The accountable person of a movement in the register of the accountable persons; `None` for a
/// movement without a person, which belongs to no one's advances. A damaged row is an error: the
/// advances without it would show a wrong debt.
fn employee_of(m: &StoredMovement) -> Result<Option<Id>> {
    match m.row.dim(AccountableRecord::F.employee.name()) {
        None | Some("") => Ok(None),
        Some(_) => Ok(Some(AccountableRecord::from_movement(m)?.employee.id())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Date {
        s.parse().expect("date")
    }

    /// Положення НБУ № 148 п. 19 (2 working days, including the day of the advance); ПКУ
    /// пп. 170.9.3 (from 01.04.2023, the end of the month after the month the action ends) and,
    /// before it, пп. 170.9.2 (the 5th banking day after the day it ends).
    #[test]
    fn the_deadline_by_the_term_in_force() {
        let cal = &NormCalendar::builtin();
        let nth_working_day_from = |d, n| nth_working_day_from(cal, d, n);
        // Thursday 05.03.2026: the action ends on Friday 06.03 → the end of April, 30.04.2026
        let end = nth_working_day_from(d("2026-03-05"), 2);
        assert_eq!(end, d("2026-03-06"));
        assert_eq!(
            Term::MonthsAfter(1).deadline(cal, end).unwrap(),
            d("2026-04-30")
        );
        // Tuesday 31.03.2026: the action ends on Wednesday 01.04 → the end of May
        let end = nth_working_day_from(d("2026-03-31"), 2);
        assert_eq!(end, d("2026-04-01"));
        assert_eq!(
            Term::MonthsAfter(1).deadline(cal, end).unwrap(),
            d("2026-05-31")
        );
        // A trip that ends on 31.12.2026 → 31.01.2027.
        assert_eq!(
            Term::MonthsAfter(1).deadline(cal, d("2026-12-31")).unwrap(),
            d("2027-01-31")
        );
        // The old term: the 5th banking day after Friday 06.03.2026, counting 09, 10, 11, 12,
        // 13.03.
        assert_eq!(
            Term::BankingDays(5).deadline(cal, d("2026-03-06")).unwrap(),
            d("2026-03-13")
        );
        // Saturday 07.03: the first working day is Monday 09.03, the second Tuesday 10.03
        assert_eq!(nth_working_day_from(d("2026-03-07"), 2), d("2026-03-10"));
    }
}
