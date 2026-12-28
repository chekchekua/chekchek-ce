//! Personnel events (`hr.personnel_history`, `hr.event.list`): every HR order of an
//! organization with its effective date and the changes of the terms «було → стало» (from the
//! register `payroll.hr`), the absences of the posted vacations, sick leaves, suspensions and
//! business trips, and the other posted personnel orders on their dates: disciplinary actions
//! and their removal, incentive orders, military registration reconciliations and reservations.

use std::collections::HashMap;

use chrono::NaiveDate;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use schemars::JsonSchema;
use serde::Serialize;

use module_sdk_ledger::typed::{FieldEnum, Ref, TypedRow};

use crate::domain::text::{OrBlank, fmt_amount, fmt_date};
use crate::hr::documents::business_trip::{BUSINESS_TRIP, BusinessTripHeader};
use crate::hr::documents::disciplinary_action::{DISCIPLINARY_ACTION, DisciplinaryActionHeader};
use crate::hr::documents::disciplinary_removal::{DISCIPLINARY_REMOVAL, DisciplinaryRemovalHeader};
use crate::hr::documents::hr_transfer::TransferKind;
use crate::hr::documents::incentive_order::{self, INCENTIVE_ORDER};
use crate::hr::documents::military_reconciliation::{
    DiscrepancyRow, MILITARY_RECONCILIATION, MilitaryReconciliationHeader, T_DISCREPANCIES,
};
use crate::hr::documents::reservation::{RESERVATION, ReservationHeader};
use crate::hr::queries::employment::{Absences, record_event};
use crate::hr::registers::payroll_hr::{HR_REGISTER, HrTermsRecord, TermsEvent};

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "HrEventChange")]
pub struct Change {
    pub field: String,
    pub label: String,
    pub before: Value,
    pub after: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "HrEvent")]
pub struct HrEvent {
    pub doc: Id,
    pub doc_type: String,
    pub number: String,
    pub date: NaiveDate,
    pub effective_date: NaiveDate,
    /// `None` for an order of the whole organization (a military registration reconciliation
    /// without discrepancies).
    pub employee: Option<Id>,
    #[serde(rename = "employee$")]
    pub employee_name: String,
    /// The kind of the event; `None` for a record of «Кадри: умови праці» without one.
    pub event: Option<HrEventKind>,
    /// The Ukrainian name of the event for the column «Подія» (`HrEventKind::label`; blank if there
    /// is no event).
    #[serde(rename = "event$")]
    pub event_label: String,
    pub summary: String,
    pub changes: Vec<Change>,
}

/// Which events a reader asked for: the dates they fall on, the employee and the types of the
/// documents (none — all).
struct EventFilter<'a> {
    from: NaiveDate,
    to: NaiveDate,
    employee: Option<Id>,
    kinds: &'a [String],
}

impl EventFilter<'_> {
    fn takes_document(&self, doc: &Document) -> bool {
        self.kinds.is_empty() || self.kinds.contains(&doc.doc_type)
    }
}

/// Events of `from..=to` (effective dates), optionally of one employee and of document types.
pub fn events(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
    employee: Option<Ref<module_sdk_ledger::kinds::Employee>>,
    kinds: &[String],
) -> Result<Vec<HrEvent>> {
    let filter = EventFilter {
        from,
        to,
        employee: employee.map(|e| e.id()),
        kinds,
    };
    let mut names = EmployeeNames::new(ctx);

    let mut out = terms_events(ctx, org, &filter, &mut names)?;
    out.extend(absence_events(ctx, org, &filter, &mut names)?);
    out.extend(order_events(ctx, org, &filter, &mut names)?);
    out.sort_by(|a, b| {
        a.effective_date
            .cmp(&b.effective_date)
            .then(a.number.cmp(&b.number))
    });
    Ok(out)
}

/// The names of the employees of the events, each card read once.
struct EmployeeNames<'a> {
    ctx: &'a ReadCtx<'a>,
    read: HashMap<Id, String>,
}

impl<'a> EmployeeNames<'a> {
    fn new(ctx: &'a ReadCtx<'a>) -> Self {
        EmployeeNames {
            ctx,
            read: HashMap::new(),
        }
    }

    /// The name of the employee; blank if there is no such card.
    fn of(&mut self, id: Id) -> Result<String> {
        if let Some(name) = self.read.get(&id) {
            return Ok(name.clone());
        }
        let name = match self.ctx.catalog_item_opt(&id)? {
            Some(item) => item.name,
            None => String::new(),
        };
        self.read.insert(id, name.clone());
        Ok(name)
    }
}

/// The hires, transfers and dismissals of the register `payroll.hr` with the changes of the terms.
fn terms_events(
    ctx: &ReadCtx<'_>,
    org: &Id,
    filter: &EventFilter<'_>,
    names: &mut EmployeeNames<'_>,
) -> Result<Vec<HrEvent>> {
    let employee = filter.employee.map(|e| e.to_string());
    let dims: Vec<&str> = employee.iter().map(String::as_str).collect();
    let mut records = ctx.info_history(HR_REGISTER, Some(org), &dims)?;
    records.sort_by_key(|r| r.period);

    let mut out = Vec::new();
    let mut last: HashMap<String, Value> = HashMap::new();
    for record in records {
        let Some(employee) = record.dims[0].clone() else {
            continue;
        };
        let id = Id::parse(&employee)?;
        // The record before this one, whatever its date: the terms «було».
        let before = last.insert(employee, record.value.clone());
        if record.period < filter.from || record.period > filter.to {
            continue;
        }
        let Some(recorder) = record.recorder else {
            continue;
        };
        let Some(doc) = ctx.document_opt(&recorder)? else {
            continue;
        };
        if !filter.takes_document(&doc) {
            continue;
        }

        let kind = record_event(&record)?;
        let changes = terms_changes(kind, before.as_ref(), &record.value);
        let mut summary = terms_heading(kind, &record);
        for change in &changes {
            summary.push_str("; ");
            summary.push_str(&change_text(ctx, change)?);
        }
        let event = kind.map(HrEventKind::of_terms);
        out.push(HrEvent {
            effective_date: record.period,
            employee: Some(id),
            employee_name: names.of(id)?,
            // A record without its event shows an empty column «Подія».
            // saturate: a record without an event has no name of it
            event_label: event.map_or("", HrEventKind::label).into(),
            event,
            summary,
            changes,
            ..HrEvent::of(&doc)
        });
    }

    Ok(out)
}

/// «було → стало» of the stored values of the terms, as they are stored. A dismissal changes no
/// terms, and a transfer that does not name a term leaves it as it was.
fn terms_changes(kind: Option<TermsEvent>, before: Option<&Value>, after: &Value) -> Vec<Change> {
    if kind == Some(TermsEvent::Dismissal) {
        return Vec::new();
    }
    let rec = HrTermsRecord::F;
    let mut changes = Vec::new();
    for (field, label) in [
        (rec.salary.name(), rec.salary.label()),
        (rec.work_rate.name(), rec.work_rate.label()),
        (rec.position.name(), rec.position.label()),
        (rec.division.name(), rec.division.label()),
        (rec.work_schedule.name(), rec.work_schedule.label()),
    ] {
        // An absent key of the stored JSON is a term not entered, like a null.
        let stored = |value: Option<&Value>| match value.and_then(|v| v.get(field)) {
            Some(v) => v.clone(),
            None => Value::Null,
        };
        let (before, after) = (stored(before), stored(Some(after)));
        if after != before && !(after.is_null() && kind == Some(TermsEvent::Transfer)) {
            changes.push(Change {
                field: field.into(),
                label: label.into(),
                before,
                after,
            });
        }
    }
    changes
}

/// `Оклад: 10 000,00 → 12 000,00`.
fn change_text(ctx: &ReadCtx<'_>, change: &Change) -> Result<String> {
    Ok(format!(
        "{}: {} → {}",
        change.label,
        term_text(ctx, change, &change.before)?,
        term_text(ctx, change, &change.after)?
    ))
}

/// A stored term for the reader: the salary as an amount, a reference by its name, any other value
/// as it is stored.
fn term_text(ctx: &ReadCtx<'_>, change: &Change, v: &Value) -> Result<String> {
    if v.is_null() {
        return Ok("—".to_string());
    }
    let Some(stored) = v.as_str() else {
        return Ok(v.to_string());
    };
    if change.field == HrTermsRecord::F.salary.name()
        && let Ok(salary) = stored.parse::<Amount>()
    {
        return Ok(fmt_amount(salary));
    }
    match Id::parse(stored) {
        Ok(id) => ctx.repr(&id.to_string()),
        Err(_) => Ok(stored.to_string()),
    }
}

/// What the order did, before the list of the changes.
fn terms_heading(kind: Option<TermsEvent>, record: &module_sdk_ledger::info::InfoRecord) -> String {
    let v = &record.value;
    let returned = v
        .as_object()
        .is_some_and(|o| !o.blank_at(HrTermsRecord::F.return_of_temp));
    match kind {
        Some(TermsEvent::Hire) => "Прийняття на роботу".to_string(),
        Some(TermsEvent::Dismissal) => format!(
            "Звільнення, останній робочий день {}",
            fmt_date(dates::prev_day(record.period))
        ),
        Some(TermsEvent::Transfer) | None if returned => {
            "Повернення з тимчасового переведення".to_string()
        }
        Some(TermsEvent::Transfer) | None if v.get(SALARY_CHANGE_KEY).is_some() => {
            "Зміна окладу".to_string()
        }
        Some(TermsEvent::Transfer) | None if expense_only(v) => {
            "Зміна рахунку витрат зарплати".to_string()
        }
        Some(TermsEvent::Transfer) | None => "Переведення".to_string(),
    }
}

/// Whether the record of the terms only sets the expense account of the wages.
pub(crate) fn expense_only(record: &Value) -> bool {
    let kind = |terms: &Row| terms.opt_text_at(HrTermsRecord::F.kind);
    record.as_object().map(kind).is_some_and(|kind| {
        kind.is_ok_and(|kind| kind.as_deref() == Some(TransferKind::ExpenseAccount.code()))
    })
}

/// The vacations, sick leaves, suspensions and business trips that touch the dates.
fn absence_events(
    ctx: &ReadCtx<'_>,
    org: &Id,
    filter: &EventFilter<'_>,
    names: &mut EmployeeNames<'_>,
) -> Result<Vec<HrEvent>> {
    let mut out = Vec::new();
    for a in Absences::load(ctx, org, None)?.list {
        if a.to < filter.from
            || a.from > filter.to
            || filter.employee.is_some_and(|e| e != a.employee)
        {
            continue;
        }
        let Some(doc) = ctx.document_opt(&a.doc)? else {
            continue;
        };
        if !filter.takes_document(&doc) {
            continue;
        }

        let (event, summary) = if doc.doc_type == BUSINESS_TRIP {
            (
                HrEventKind::BusinessTrip,
                format!(
                    "Відрядження: {} {}–{}",
                    doc.header
                        .read_or_default(BusinessTripHeader::F.destination)?,
                    fmt_date(a.from),
                    fmt_date(a.to)
                ),
            )
        } else {
            (
                HrEventKind::Absence,
                format!("{} {}", a.kind.label(), a.period_text()),
            )
        };
        out.push(HrEvent {
            effective_date: a.from,
            employee: Some(a.employee),
            employee_name: names.of(a.employee)?,
            event: Some(event),
            event_label: event.label().into(),
            summary,
            ..HrEvent::of(&doc)
        });
    }

    Ok(out)
}

/// The other personnel orders ([`orders`]) on their dates.
fn order_events(
    ctx: &ReadCtx<'_>,
    org: &Id,
    filter: &EventFilter<'_>,
    names: &mut EmployeeNames<'_>,
) -> Result<Vec<HrEvent>> {
    let mut out = Vec::new();
    for order in orders(ctx, org, filter)? {
        if filter.employee.is_some() && order.employee != filter.employee {
            continue;
        }
        out.push(HrEvent {
            employee: order.employee,
            // An order of the whole organization names no employee.
            employee_name: match order.employee {
                Some(id) => names.of(id)?,
                None => String::new(),
            },
            event: Some(order.event),
            event_label: order.event.label().into(),
            summary: order.summary,
            ..HrEvent::of(&order.doc)
        });
    }
    Ok(out)
}

impl HrEvent {
    /// An event of the document on its own date; the reader fills the rest.
    fn of(doc: &Document) -> Self {
        HrEvent {
            doc: doc.id,
            doc_type: doc.doc_type.clone(),
            number: doc.number.clone(),
            date: doc.date,
            effective_date: doc.date,
            employee: None,
            employee_name: String::new(),
            event: None,
            event_label: String::new(),
            summary: String::new(),
            changes: Vec::new(),
        }
    }
}

/// The kind of a personnel event of `hr.event.list`; its label is the column «Подія» of the journal
/// (`event$`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, module_sdk_ledger::CodeEnum)]
pub enum HrEventKind {
    #[value(code = "HIRE", label = "Прийняття")]
    Hire,
    #[value(code = "TRANSFER", label = "Переведення")]
    Transfer,
    #[value(code = "DISMISSAL", label = "Звільнення")]
    Dismissal,
    /// An absence of the employee: a leave, a sick leave, a suspension… (`AbsenceKind`).
    #[value(code = "ABSENCE", label = "Відсутність")]
    Absence,
    #[value(code = "BUSINESS_TRIP", label = "Відрядження")]
    BusinessTrip,
    #[value(code = "DISCIPLINARY", label = "Дисциплінарне стягнення")]
    Disciplinary,
    #[value(code = "DISCIPLINARY_REMOVAL", label = "Зняття стягнення")]
    DisciplinaryRemoval,
    #[value(code = "INCENTIVE", label = "Заохочення")]
    Incentive,
    #[value(
        code = "MILITARY_RECONCILIATION",
        label = "Звіряння військового обліку"
    )]
    MilitaryReconciliation,
    #[value(code = "RESERVATION", label = "Бронювання")]
    Reservation,
}

module_sdk_ledger::labelled_codes!(HrEventKind, "HrEventKind");

impl HrEventKind {
    /// The event of a record of «Кадри: умови праці».
    fn of_terms(e: TermsEvent) -> HrEventKind {
        match e {
            TermsEvent::Hire => HrEventKind::Hire,
            TermsEvent::Transfer => HrEventKind::Transfer,
            TermsEvent::Dismissal => HrEventKind::Dismissal,
        }
    }

    /// The event of «Кадри: умови праці» it is (a hire, a transfer, a dismissal), if any.
    pub fn terms(self) -> Option<TermsEvent> {
        TermsEvent::ALL
            .iter()
            .copied()
            .find(|&t| HrEventKind::of_terms(t) == self)
    }
}

/// The key with which a salary change (`hr.salary_change`) marks its `payroll.hr` record.
const SALARY_CHANGE_KEY: &str = "salaryChange";

/// The label of the value of a code field (empty if blank or unknown).
fn enum_label<E: FieldEnum + module_sdk_ledger::typed::FieldValue>(
    row: &Row,
    f: module_sdk_ledger::typed::FieldId<E, impl Sized>,
) -> Result<String> {
    Ok(row.read(f)?.map(|k| k.label().to_string()).or_blank())
}

/// A text field: empty if blank; a damaged one is an error of the field.
fn text(row: &Row, f: module_sdk_ledger::typed::FieldId<String, impl Sized>) -> Result<String> {
    row.read_or_default(f)
}

/// An order of the journal.
struct OrderEvent {
    doc: Document,
    employee: Option<Id>,
    event: HrEventKind,
    summary: String,
}

/// The other personnel orders posted on the dates of the filter (by the date of the order).
fn orders(ctx: &ReadCtx<'_>, org: &Id, filter: &EventFilter<'_>) -> Result<Vec<OrderEvent>> {
    let types: Vec<String> = [
        DISCIPLINARY_ACTION,
        DISCIPLINARY_REMOVAL,
        INCENTIVE_ORDER,
        MILITARY_RECONCILIATION,
        RESERVATION,
    ]
    .into_iter()
    .filter(|t| ctx.app().document_meta(t).is_some())
    .filter(|t| filter.kinds.is_empty() || filter.kinds.iter().any(|k| k == t))
    .map(str::to_string)
    .collect();
    if types.is_empty() {
        return Ok(Vec::new());
    }

    let docs = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(types),
        from: Some(filter.from),
        to: Some(filter.to),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;
    let mut out = Vec::new();
    for d in docs {
        let (event, lines) = match d.doc_type.as_str() {
            DISCIPLINARY_ACTION => (HrEventKind::Disciplinary, vec![disciplinary_line(&d)?]),
            DISCIPLINARY_REMOVAL => (
                HrEventKind::DisciplinaryRemoval,
                vec![removal_line(ctx, &d)?],
            ),
            INCENTIVE_ORDER => (HrEventKind::Incentive, incentive_lines(&d)?),
            MILITARY_RECONCILIATION => (
                HrEventKind::MilitaryReconciliation,
                reconciliation_lines(&d)?,
            ),
            RESERVATION => (HrEventKind::Reservation, vec![reservation_line(&d)?]),
            _ => continue,
        };
        out.extend(lines.into_iter().map(|(employee, summary)| OrderEvent {
            doc: d.clone(),
            employee,
            event,
            summary,
        }));
    }

    Ok(out)
}

/// The employee of a line of an order (none for the whole organization) and its text.
type OrderLine = (Option<Id>, String);

fn disciplinary_line(d: &Document) -> Result<OrderLine> {
    let f = DisciplinaryActionHeader::F;
    let summary = format!(
        "Дисциплінарне стягнення: {} — {}",
        enum_label(&d.header, f.kind)?.to_lowercase(),
        text(&d.header, f.violation)?
    );
    Ok((d.header.read(f.employee)?.map(|e| e.id()), summary))
}

fn removal_line(ctx: &ReadCtx<'_>, d: &Document) -> Result<OrderLine> {
    let f = DisciplinaryRemovalHeader::F;
    let action = match d.header.read(f.action)? {
        Some(a) => ctx.document_opt(&a.id())?,
        None => None,
    };
    let action = match action {
        Some(a) => format!(" {} від {}", a.number, fmt_date(a.date)),
        None => String::new(),
    };
    Ok((
        d.header.read(f.employee)?.map(|e| e.id()),
        format!("Зняття дисциплінарного стягнення{action} (ч. 2 ст. 151 КЗпП)"),
    ))
}

fn incentive_lines(d: &Document) -> Result<Vec<OrderLine>> {
    let line = incentive_order::IncentiveLine::F;
    let mut out = Vec::new();
    for r in d.rows(incentive_order::T_ROWS) {
        let mut summary = format!(
            "Заохочення: {}",
            incentive_order::row_kind_label(r)?.to_lowercase()
        );
        if let Some(a) = r.read(line.amount)?
            && a.is_positive()
        {
            summary.push_str(&format!(" {}", fmt_amount(a)));
        }
        let reason = text(r, line.reason)?;
        if !reason.is_empty() {
            summary.push_str(&format!(" — {reason}"));
        }
        out.push((r.read(line.employee)?.map(|e| e.id()), summary));
    }
    Ok(out)
}

/// A line per discrepancy; a reconciliation without them is one line of the organization.
fn reconciliation_lines(d: &Document) -> Result<Vec<OrderLine>> {
    let kind = enum_label(&d.header, MilitaryReconciliationHeader::F.kind)?;
    let row = DiscrepancyRow::F;
    let mut out = Vec::new();
    for r in d.rows(T_DISCREPANCIES) {
        let fixed = if r.read(row.fixed)?.is_some_and(|b| b) {
            ", виправлено"
        } else {
            ""
        };
        out.push((
            r.read(row.employee)?.map(|e| e.id()),
            format!("{kind}: розбіжність «{}»{fixed}", text(r, row.field)?),
        ));
    }
    if out.is_empty() {
        out.push((None, format!("{kind}: розбіжностей немає")));
    }
    Ok(out)
}

fn reservation_line(d: &Document) -> Result<OrderLine> {
    let f = ReservationHeader::F;
    let mut summary = format!(
        "Бронювання: {}",
        enum_label(&d.header, f.status)?.to_lowercase()
    );
    if let Some(v) = d.header.read(f.valid_to)? {
        summary.push_str(&format!(", відстрочка до {}", fmt_date(v)));
    }
    Ok((d.header.read(f.employee)?.map(|e| e.id()), summary))
}
