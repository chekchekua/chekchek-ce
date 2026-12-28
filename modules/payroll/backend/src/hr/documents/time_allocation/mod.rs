//! «Облік часу за об'єктами витрат» (`hr.time_allocation`): the primary document (Закон № 996-XIV
//! ст. 9) on what the employees spent the hours of a month on, by cost object or by direction
//! (idle time, sales, research, administration, training, waiting for work). It posts no entries:
//! the hours go to the register `hr.hours_by_cost_object`, and the closing allocates the labour
//! costs of 23 by them (НП(С)БО 16 п. 11, 13).
//!
//! The document does not replace the timesheet П-5: the salary follows the timesheet. Hours here over
//! the hours worked in it ([`hours::WorkedHours`]) are a warning, not an error: no norm ties the two,
//! and the program does not know which of the documents is wrong (Закон «Про оплату праці» ст. 30
//! ч. 2 asks for a reliable record of the work done). The closing repeats the warning and shares the
//! costs by the greater of the two. A contractor is not on the timesheet, so there is nothing to
//! compare.

pub mod fill;
pub mod hours;
pub mod model;
pub mod print {
    pub mod time_allocation_print;
}

pub use model::{
    TimeAllocationHeader, TimeAllocationRow, TimeAllocationTables, TimeAllocationTotals, target_of,
};

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use module_sdk_ledger::analytics::object::{ClosingMode, CostObjectCard, cost_object_card};
use module_sdk_ledger::caps::Cap;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel::Hours;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::LaborHoursRow;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocDraft, DocInvariants, FieldSet, Ref, RegisterRecord, TypedRow};

use crate::domain::text::fmt_date;
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::registers::hr_hours_by_cost_object::{CostObjectHoursMove, HOURS_BY_COST_OBJECT};
use crate::hr::rules::notices::HrDocNotice as N;
use hours::{ByDay, WorkedHours, allocated_elsewhere, total};

pub const TIME_ALLOCATION: &str = "hr.time_allocation";
/// The command «Заповнити» of the form.
pub const FILL: &str = "hr.timeAllocation.fill";

module_sdk_ledger::document_kind!(
    /// «Облік часу за об'єктами витрат».
    pub TimeAllocation = TIME_ALLOCATION
);

impl DocumentType for TimeAllocation {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            TIME_ALLOCATION,
            "Облік часу за об'єктами витрат",
            "Облік часу за об'єктами витрат",
        )
        .keywords(&[
            "облік часу за проєктами",
            "години за проєктами",
            "розподіл робочого часу",
            "розподіл зарплати за проєктами",
            "таймшит",
        ])
        .moves(&[HOURS_BY_COST_OBJECT])
        // The closing shares the labour costs by these hours and refers to the document.
        .capability(Cap::LaborHours)
        .number_prefix("ОЧ-")
        .printable()
        .header_of::<TimeAllocationHeader>()
        .tables_of::<TimeAllocationTables>()
        .totals_of::<TimeAllocationTotals>()
        .command(
            DocumentCommand::new(FILL, "Заповнити")
                .hint("Години явки з проведеного табеля місяця, які ще не розподілено")
                .needs(&[TimeAllocationHeader::F.period.name()]),
        )
    }

    fn new_draft(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        _based_on: Option<&Document>,
    ) -> Result<()> {
        // The last day of the month asked for; the rule of «Місяць» gives the month, and it follows
        // the date.
        doc.date = Period::of(doc.date).last_day();
        Ok(())
    }

    fn fill(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let (mut all, mut unallocated) = (Hours::ZERO, Hours::ZERO);
        let f = TimeAllocationRow::F;
        for row in doc.rows(TimeAllocationTables::F.rows.name()) {
            let Some(hours) = row.read(f.hours)? else {
                continue;
            };
            all += hours;
            if row.read(f.cost_object)?.is_none() && row.read(f.direction)?.is_none() {
                unallocated += hours;
            }
        }
        let t = TimeAllocationTotals::F;
        doc.totals.write(t.hours, all);
        doc.totals.write(t.unallocated_hours, unallocated);
        Ok(())
    }

    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Commit || !out.shows_warnings() {
            return Ok(());
        }
        let Some(period) = doc.header.read(TimeAllocationHeader::F.period)? else {
            return Ok(());
        };
        warn_over_timesheet(ctx, doc, period, out)
    }

    fn post(&self, _ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let mut set = MovementSet::new();
        let period = doc.header.read_req(TimeAllocationHeader::F.period)?;
        for r in doc.table(TimeAllocationTables::F.rows)? {
            let day = day_of(r.work_date, period);
            set.movement(
                CostObjectHoursMove {
                    employee: r.employee,
                    cost_object: r.cost_object,
                    direction: r.direction,
                    hours: Qty::new(r.hours.value()),
                }
                .receipt()
                .at(Moment::new(day, doc.seq)),
            );
        }
        Ok(set)
    }
}

/// The day of the hours: a row without a day belongs to the last day of its month.
pub fn day_of(day: Option<NaiveDate>, period: Period) -> NaiveDate {
    match day {
        Some(day) => day,
        None => period.last_day(),
    }
}

/// The rows of the posted documents of `org` for `period`
/// ([`module_sdk_ledger::ports::LaborHours::rows`]).
pub fn posted_rows(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: Ref<Organization>,
    period: Period,
) -> Result<Vec<LaborHoursRow>> {
    let mut out = Vec::new();
    for doc in ctx.posted_documents_of_period(&org.id(), &[TIME_ALLOCATION], period, period)? {
        for r in doc.table(TimeAllocationTables::F.rows)? {
            out.push(LaborHoursRow {
                employee: r.employee,
                target: target_of(r.cost_object, r.direction, r.analytics),
                hours: r.hours,
                day: r.work_date,
            });
        }
    }
    Ok(out)
}

/// The invariants of the document: a row names a cost object or a direction, not both; its hours
/// are positive; its object is one that costs can be collected on; an object that is capitalized
/// takes hours only from the date its criteria are met.
impl DocInvariants for TimeAllocation {
    type Reading = DocDraft<TimeAllocation>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let rows = TimeAllocationTables::F.rows;
        let Some(period) = doc.header.period else {
            return Ok(());
        };
        if !period.contains(doc.doc.date) {
            errors.push(FieldError::new(
                "date",
                format!("Дата документа має належати місяцю {}", period.label_ua()),
            ));
        }
        if doc.tables.rows.is_empty() {
            errors.push(FieldError::new(
                rows.name(),
                "Додайте хоча б один рядок: працівник і години",
            ));
        }
        let mut objects: BTreeMap<Id, Option<CostObjectCard>> = BTreeMap::new();
        for (i, r) in doc.tables.rows.iter().enumerate() {
            check_row(i, r, period, errors);
            let Some(object) = r.cost_object else {
                continue;
            };
            let card = match objects.entry(object.id()) {
                Entry::Occupied(known) => known.into_mut(),
                Entry::Vacant(new) => new.insert(cost_object_card(ctx, object)?),
            };
            if let Some(card) = card {
                check_object(i, card, r.work_date, period, errors);
            }
        }
        Ok(())
    }
}

type RowDraft = <TimeAllocationRow as FieldSet>::Draft;

/// The rules of one row by itself.
fn check_row(i: usize, r: &RowDraft, period: Period, errors: &mut Vec<FieldError>) {
    let (rows, f) = (TimeAllocationTables::F.rows, TimeAllocationRow::F);
    if r.cost_object.is_some() && r.direction.is_some() {
        errors.push(rows.row_error(
            i,
            f.direction,
            "вкажіть або об'єкт витрат, або напрям: година належить чомусь одному",
        ));
    }
    if r.direction.is_none() && r.analytics.as_ref().is_some_and(|a| !a.is_empty()) {
        errors.push(rows.row_error(
            i,
            f.analytics,
            "аналітику вказують лише в рядку напряму; у рядку об'єкта вона береться з об'єкта витрат",
        ));
    }
    if r.hours.is_some_and(|h| !h.is_positive()) {
        errors.push(rows.row_error(i, f.hours, "вкажіть години, більші за нуль"));
    }
    if r.work_date.is_some_and(|d| !period.contains(d)) {
        errors.push(rows.row_error(
            i,
            f.work_date,
            format!("день має належати місяцю документа — {}", period.label_ua()),
        ));
    }
}

/// The rules of the cost object of a row. The costs of a development are an asset only from the day
/// its criteria are met (НП(С)БО 8 п. 7, 8), and are expenses of the period before it (п. 9).
fn check_object(
    i: usize,
    card: &CostObjectCard,
    day: Option<NaiveDate>,
    period: Period,
    errors: &mut Vec<FieldError>,
) {
    let (rows, f) = (TimeAllocationTables::F.rows, TimeAllocationRow::F);
    if !card.may_be_cost_object {
        errors.push(rows.row_error(
            i,
            f.cost_object,
            format!(
                "«{}» не може бути об'єктом витрат: у його виді аналітики немає позначки «Може бути об'єктом витрат»",
                card.name
            ),
        ));
        return;
    }
    let (Some(ClosingMode::Capitalized), Some(from)) =
        (card.data.closing_mode, card.data.criteria_date)
    else {
        return;
    };

    // The last day the row can stand for.
    let last = day_of(day, period);
    if last < from {
        errors.push(rows.row_error(
            i,
            f.cost_object,
            format!(
                "витрати на «{}» капіталізуються з {}: години до {} вкажіть за напрямом «Дослідження й розробки»",
                card.name,
                fmt_date(from),
                fmt_date(from)
            ),
        ));
    } else if day.is_none() && from > period.first_day() {
        errors.push(rows.row_error(
            i,
            f.work_date,
            format!(
                "вкажіть день: витрати на «{}» капіталізуються з {}, години до й після цієї дати обліковуються окремо",
                card.name,
                fmt_date(from)
            ),
        ));
    }
}

/// The warnings on the hours allocated against the hours of the timesheet: of the month and of a day
/// that a row names. One warning per employee, on the row that goes over.
fn warn_over_timesheet(
    ctx: &dyn BoundedReads,
    doc: &Document,
    period: Period,
    out: &mut DocChecks,
) -> Result<()> {
    let (rows, f) = (TimeAllocationTables::F.rows, TimeAllocationRow::F);
    let entered = doc.table(rows)?;
    let ids: BTreeSet<Id> = entered.iter().map(|r| r.employee.id()).collect();
    let worked = WorkedHours::load(ctx, &doc.org, period)?;
    let mut used: BTreeMap<Id, Used> = BTreeMap::new();
    for (id, other) in allocated_elsewhere(ctx, doc, period, &ids)? {
        let u = used.entry(id).or_default();
        for (day, hours) in other {
            u.add(day, hours);
        }
    }

    let mut named: BTreeSet<Id> = BTreeSet::new();
    for (i, r) in entered.iter().enumerate() {
        let id = r.employee.id();
        let Some(days) = worked.of(&id) else {
            let emp = Employee::load(ctx, &id)?;
            if !emp.employment.is_contractor() && named.insert(id) {
                out.notice(Notice::on(
                    N::TimeAllocationNoTimesheet,
                    rows.row_error(
                        i,
                        f.employee,
                        format!(
                            "«{}»: за {} немає проведеного табеля з відмітками за днями — звірити години ні з чим",
                            emp.name,
                            period.label_ua()
                        ),
                    ),
                ));
            }
            continue;
        };
        if named.contains(&id) {
            continue;
        }
        let u = used.entry(id).or_default();
        u.add(r.work_date, r.hours);
        if let Some(over) = u.over(days, r.work_date) {
            named.insert(id);
            out.notice(Notice::on(
                N::TimeAllocationOverTimesheet,
                rows.row_error(i, f.hours, over),
            ));
        }
    }
    Ok(())
}

/// What to check when the hours differ (КЗпП ст. 106 ч. 1).
const WHICH_IS_WRONG: &str = "перевірте табель (надурочні оплачуються в подвійному розмірі, ст. 106 КЗпП) або години цього документа";

/// The hours of a day; a day without a mark has none.
fn on_day(days: &ByDay, day: NaiveDate) -> Hours {
    match days.get(&day) {
        Some(hours) => *hours,
        None => Hours::ZERO,
    }
}

/// The hours of an employee allocated so far.
#[derive(Debug, Clone, Default)]
struct Used {
    month: Hours,
    by_day: ByDay,
}

impl Used {
    fn add(&mut self, day: Option<NaiveDate>, hours: Hours) {
        self.month += hours;
        if let Some(day) = day {
            *self.by_day.entry(day).or_insert(Hours::ZERO) += hours;
        }
    }

    /// The text of the excess over the timesheet, by the day of the last row or by the month.
    fn over(&self, worked: &ByDay, day: Option<NaiveDate>) -> Option<String> {
        if let Some(day) = day {
            let sheet = on_day(worked, day);
            let here = on_day(&self.by_day, day);
            if here > sheet {
                return Some(format!(
                    "За {} розподілено {}, а за табелем — {}: {}",
                    fmt_date(day),
                    here.format_ua(),
                    sheet.format_ua(),
                    WHICH_IS_WRONG
                ));
            }
        }
        let sheet = total(worked);
        (self.month > sheet).then(|| {
            format!(
                "За місяць розподілено {}, а за табелем — {}: {}",
                self.month.format_ua(),
                sheet.format_ua(),
                WHICH_IS_WRONG
            )
        })
    }
}

/// Registers the document type and its print form.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.document(TimeAllocation)
        .place("hr", 63)
        .print(print::time_allocation_print::TimeAllocationPrint)
        .typed::<TimeAllocation>()
        .invariants();
}
