//! The provider of `module_sdk_ledger::ports::Staffing`: the hire and dismissal orders of the
//! information register `payroll.hr` ([`HR_REGISTER`]); the posted long absences that keep the job:
//! the maternity leave, the leave to care for a child (`vacationKind` `CHILDCARE`, `CHILDCARE6`)
//! and the call-up for military service (`hr.military_call_up`, `event = CALL_UP`); the headcount
//! of a month ([`crate::hr::queries::headcount`], as in `payroll.headcount.get`); the workers of a
//! month for the statistical forms ([`crate::hr::queries::workers`]); and the employer's ЄСВ by
//! document and person (the register `payroll.taxes` of «Зарплата», through its facade).

use chrono::NaiveDate;
use module_sdk_ledger::kinds::{Employee, Organization};
use module_sdk_ledger::ports::{
    AbsenceKind, EmployerContribution, HrEvent, LongAbsence, MonthHeadcount, Staffing, WorkerMonth,
};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocFields, Kind, Ref, TypedRow};

use crate::hr::model::catalogs::employee::Employee as EmployeeCard;
use crate::hr::queries::employment::Timeline;
use crate::hr::queries::employment::doc_types::{MATERNITY_LEAVE, MILITARY_CALL_UP, VACATION};
use crate::hr::queries::headcount::headcount;
use crate::hr::registers::payroll_hr::{HR_REGISTER, TermsEvent};

/// Fields of the long-absence documents, read here by name whatever the document type (a maternity
/// leave of the payroll, a vacation, a call-up). This is not a form.
#[derive(DocFields, Debug, Clone, PartialEq)]
struct AbsenceHeader {
    #[field(label = "Працівник")]
    employee: Option<Ref<Employee>>,
    #[field(label = "Дата початку")]
    start_date: Option<NaiveDate>,
    #[field(label = "Дата закінчення")]
    end_date: Option<NaiveDate>,
    #[field(label = "Вид відпустки")]
    vacation_kind: Option<String>,
    #[field(label = "Подія")]
    event: Option<String>,
}

/// The field of the header that tells a long absence of a type from the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Which {
    /// Every document of the type.
    Any,
    VacationKind,
    Event,
}

/// The long absences: `(type, the field, its values, kind)`.
const ABSENCES: &[(&str, Which, &[&str], AbsenceKind)] = &[
    (MATERNITY_LEAVE, Which::Any, &[], AbsenceKind::Maternity),
    // The leave to care for a child up to 3 and, by a medical opinion, up to 6 years (ч. 3 ст. 18
    // Закону «Про відпустки»).
    (
        VACATION,
        Which::VacationKind,
        &["CHILDCARE", "CHILDCARE6"],
        AbsenceKind::ChildCare,
    ),
    // The call-up, not the return (`CallUpEvent::CallUp`).
    (
        MILITARY_CALL_UP,
        Which::Event,
        &["CALL_UP"],
        AbsenceKind::Mobilization,
    ),
];

/// [`Staffing`] over the personnel records of the module.
pub struct StaffingPort;

impl Staffing for StaffingPort {
    fn hr_events(
        &self,
        ctx: &dyn BoundedReads,
        org: &Id,
        employee: module_sdk_ledger::typed::Ref<module_sdk_ledger::kinds::Employee>,
    ) -> Result<Vec<(Date, HrEvent)>> {
        let mut out = Vec::new();
        for r in ctx.info_history(HR_REGISTER, Some(org), &[&employee.id().to_string()])? {
            // A blank event means there is no event; a damaged one is an error of the field.
            let event = crate::hr::queries::employment::record_event(&r)?;
            match event {
                Some(TermsEvent::Hire) => out.push((r.period, HrEvent::Hire)),
                Some(TermsEvent::Dismissal) => out.push((r.period, HrEvent::Dismissal)),
                Some(TermsEvent::Transfer) | None => {}
            }
        }
        Ok(out)
    }

    /// The position under the terms in force on the date (from the hire and transfer orders, or
    /// from the card for an employment taken over without an order); outside an employment, the
    /// card's position.
    fn position_on(
        &self,
        ctx: &dyn BoundedReads,
        org: &Id,
        employee: module_sdk_ledger::typed::Ref<module_sdk_ledger::kinds::Employee>,
        on: NaiveDate,
    ) -> Result<Option<Id>> {
        let emp = EmployeeCard::load(ctx, &employee.id())?;
        let timeline = Timeline::load(ctx, org, &emp)?;
        Ok(timeline
            .terms_on(on)
            .and_then(|t| t.value().position)
            .or(emp.position))
    }

    /// The division under the terms in force on the date; outside an employment, the card's one.
    fn division_on(
        &self,
        ctx: &dyn BoundedReads,
        org: &Id,
        employee: module_sdk_ledger::typed::Ref<module_sdk_ledger::kinds::Employee>,
        on: NaiveDate,
    ) -> Result<Option<Id>> {
        let emp = EmployeeCard::load(ctx, &employee.id())?;
        let timeline = Timeline::load(ctx, org, &emp)?;
        Ok(timeline
            .terms_on(on)
            .and_then(|t| t.value().division)
            .or(emp.division))
    }

    fn long_absences(
        &self,
        ctx: &dyn BoundedReads,
        org: &Id,
        employee: module_sdk_ledger::typed::Ref<module_sdk_ledger::kinds::Employee>,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<LongAbsence>> {
        let who = employee.id();

        // Reads this one employee's documents (a party field of every type of ABSENCES), of any
        // date: the window applies to the days of the absence, not to the date of its order.
        let types: Vec<&str> = ABSENCES.iter().map(|(t, _, _, _)| *t).collect();
        let docs = ctx.posted_documents_of_party(org, &types, employee.into(), None, None)?;
        let mut out = Vec::new();
        for d in docs {
            let Some((_, which, values, kind)) =
                ABSENCES.iter().find(|(t, _, _, _)| *t == d.doc_type)
            else {
                continue;
            };
            let f = AbsenceHeader::F;
            let value = match which {
                Which::Any => String::new(),
                Which::VacationKind => d.header.read_or_default(f.vacation_kind)?,
                Which::Event => d.header.read_or_default(f.event)?,
            };
            if !values.is_empty() && !values.contains(&value.as_str()) {
                continue;
            }
            if let (Some(employee), Some(start), Some(end)) = (
                d.header.read(f.employee)?,
                d.header.read(f.start_date)?,
                d.header.read(f.end_date)?,
            ) && start <= end
                && employee.id() == who
                && start <= to
                && from <= end
            {
                out.push(LongAbsence {
                    employee: employee.id(),
                    kind: *kind,
                    from: start,
                    to: end,
                });
            }
        }

        Ok(out)
    }

    fn month_headcount(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        period: Period,
    ) -> Result<MonthHeadcount> {
        let own = ctx.catalog_item_opt(org)?;
        if own.is_none_or(|item| item.catalog_type != Organization::CODE) {
            return Err(Error::field("org", "Організацію не знайдено"));
        }
        let h = headcount(ctx, org, period)?;
        Ok(MonthHeadcount {
            average_rounded: h.average_rounded(),
            employees: h.employees(),
        })
    }

    fn month_workers(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        period: Period,
    ) -> Result<Vec<WorkerMonth>> {
        let own = ctx.catalog_item_opt(org)?;
        if own.is_none_or(|item| item.catalog_type != Organization::CODE) {
            return Err(Error::field("org", "Організацію не знайдено"));
        }
        crate::hr::queries::workers::month_workers(ctx, org, period)
    }

    fn employer_contributions(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        from: Date,
        to: Date,
    ) -> Result<Vec<EmployerContribution>> {
        crate::payroll::employer_contributions(ctx, org, from, to)
    }
}
