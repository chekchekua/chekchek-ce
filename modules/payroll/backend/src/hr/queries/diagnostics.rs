//! HR diagnostics of the closing step `payroll.check`: the staffing table exceeded; employees on
//! shift or summarized schedules without a timesheet; overdue vacation notices; expired fixed-term
//! contracts whose employee keeps working (ст. 39-1 КЗпП: the contract becomes indefinite);
//! probation ending soon; documents paid by the average that were posted with a preliminary average
//! before the payroll of the month. Without a staffing table, schedules or a vacation schedule the
//! checks are silent: an enterprise that keeps none of them is not blamed for what it does not
//! keep.

use chrono::{Days, NaiveDate};
use module_sdk_ledger::info::InfoRecord;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldId, TypedRow};

use crate::domain::text::{OrBlank, fmt_date};
use crate::hr::documents::disciplinary_action::DisciplinaryActionHeader;
use crate::hr::documents::hire::HireHeader;
use crate::hr::documents::time_sheet::Timesheets;
use crate::hr::documents::{average_check, tck_notice, vacation_schedule};
use crate::hr::model::catalogs::employee::{Employee, EmployeeTerms};
use crate::hr::model::catalogs::work_schedule::{ScheduleKind, Schedules};
use crate::hr::queries::employment::{Absences, Timeline, doc_types};
use crate::hr::queries::probation::probation_end;
use crate::hr::queries::staffing::vacancies;
use crate::hr::queries::{discipline, military};
use crate::hr::registers::payroll_hr::{HR_REGISTER, HrTermsRecord};
use crate::hr::reports::common::recorded;
use crate::hr::rules::notices::HrClosingNotice as N;
use crate::model::settings::DIAGNOSTICS_HORIZON_DAYS;

/// The diagnostics of an organization for a month. `paid_in_full` tells whether a document paid by
/// an average has been paid to the employee in full by the end of a day (the settlements of the
/// payroll, `payroll.average_up_to_date`).
pub fn collect(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    paid_in_full: &dyn Fn(&Id, NaiveDate) -> Result<bool>,
) -> Result<Vec<Diagnostic>> {
    let mut out = staff_over(ctx, org, period.last_day())?;
    out.extend(EmployeeChecks::load(ctx, org, period)?.run()?);
    out.extend(tck_notices(ctx, org, period.last_day())?);
    out.extend(hires_without_military_data(ctx, org, period)?);
    out.extend(vacation_notices(ctx, org, period)?);
    out.extend(super::sick_percent_check::diagnostics(ctx, org, period)?);
    out.extend(f5(ctx, org, period)?);
    out.extend(average_check::closing(ctx, org, period, paid_in_full)?);
    Ok(out)
}

/// Positions occupied above the staffing table on `on`.
fn staff_over(ctx: &ReadCtx<'_>, org: &Id, on: NaiveDate) -> Result<Vec<Diagnostic>> {
    let mut out = Vec::new();
    let (doc, rows) = vacancies(ctx, org, on)?;
    if doc.is_none() {
        return Ok(out);
    }
    let name = |id: Option<Id>| -> Result<String> {
        Ok(id.map(|i| ctx.repr(&i.to_string())).transpose()?.or_blank())
    };
    for r in rows.iter().filter(|r| r.occupied > r.units) {
        out.push(
            Notice::new(
                N::StaffOver,
                format!(
                    "Посада «{}» у підрозділі «{}» на {}: зайнято {}, штатних одиниць {}",
                    name(r.position.map(|p| p.id()))?,
                    name(r.division.map(|d| d.id()))?,
                    fmt_date(on),
                    r.occupied.value().normalize(),
                    r.units.value().normalize()
                ),
            )
            .into(),
        );
    }
    Ok(out)
}

/// The checks of the employees who worked in the month.
struct EmployeeChecks<'a> {
    ctx: &'a ReadCtx<'a>,
    org: &'a Id,
    period: Period,
    today: NaiveDate,
    /// The last day on which an ending probation is reported.
    probation_until: NaiveDate,
    schedules: Schedules,
    sheets: Timesheets,
    absences: Absences,
}

impl<'a> EmployeeChecks<'a> {
    fn load(ctx: &'a ReadCtx<'a>, org: &'a Id, period: Period) -> Result<Self> {
        let today = ctx.today();
        let ahead = DIAGNOSTICS_HORIZON_DAYS.get(ctx)?;
        Ok(EmployeeChecks {
            ctx,
            org,
            period,
            today,
            probation_until: dates::add_days(today, ahead.get()),
            schedules: Schedules::load(ctx, org)?,
            sheets: Timesheets::load(ctx, org, None)?,
            absences: Absences::load(ctx, org, None)?,
        })
    }

    fn run(&self) -> Result<Vec<Diagnostic>> {
        let mut out = Vec::new();
        for emp in Employee::list(self.ctx, self.org)? {
            if emp.employment.is_contractor() {
                continue;
            }
            let tl = Timeline::load(self.ctx, self.org, &emp)?;
            if !tl.employed_any(self.period.first_day(), self.period.last_day()) {
                continue;
            }
            let dates = DatesInForce::load(self.ctx, self.org, &emp)?;
            out.extend(self.timesheet_missing(&emp, &tl));
            out.extend(self.contract_expired(&emp, &tl, &dates)?);
            out.extend(self.probation_ending(&emp, &tl, &dates)?);
        }
        Ok(out)
    }

    /// A shift or summarized schedule without a timesheet for the month.
    fn timesheet_missing(&self, emp: &Employee, tl: &Timeline) -> Option<Diagnostic> {
        let s = self.schedules.of(emp, tl, self.period.last_day());
        let needs_sheet =
            matches!(s.kind, ScheduleKind::Roster | ScheduleKind::Cycle) || s.summarized;
        if !needs_sheet || self.sheets.worked(&emp.id, self.period).is_some() {
            return None;
        }
        Some(
            Notice::new(
                N::TimesheetMissing,
                format!(
                    "«{}» працює за графіком «{}», а табеля за {} немає",
                    emp.name,
                    s.name,
                    self.period.label_ua()
                ),
            )
            .into(),
        )
    }

    /// A fixed-term contract that ended in the month or before, while the employee keeps working.
    fn contract_expired(
        &self,
        emp: &Employee,
        tl: &Timeline,
        dates: &DatesInForce,
    ) -> Result<Option<Diagnostic>> {
        let Some(contract_end) = dates.latest(
            HrTermsRecord::F.contract_end.any(),
            EmployeeTerms::F.contract_end.any(),
        )?
        else {
            return Ok(None);
        };
        let still_works = contract_end < self.period.last_day()
            && tl.is_employed_on(contract_end + Days::new(1))
            && tl
                .employment_end(contract_end)
                .is_none_or(|dismissed| dismissed > contract_end);
        if !still_works {
            return Ok(None);
        }
        Ok(Some(
            Notice::new(
                N::ContractExpiredWorking,
                format!(
                    "Строковий договір «{}» закінчився {}, а працівник працює далі",
                    emp.name,
                    fmt_date(contract_end)
                ),
            )
            .cause("ч. 1 ст. 39-1 КЗпП: якщо після закінчення строку трудові відносини фактично тривають і жодна із сторін не вимагає їх припинення, дія договору вважається продовженою на невизначений строк")
            .into(),
        ))
    }

    /// A probation that ends within the horizon of the diagnostics. The days the employee did not
    /// work are not in its term (ч. 3 ст. 27 КЗпП).
    fn probation_ending(
        &self,
        emp: &Employee,
        tl: &Timeline,
        dates: &DatesInForce,
    ) -> Result<Option<Diagnostic>> {
        let Some(order_end) = dates.latest(
            HrTermsRecord::F.probation_end.any(),
            EmployeeTerms::F.probation_end.any(),
        )?
        else {
            return Ok(None);
        };
        let start = tl.employment_start(self.today);
        let (ends, _) = probation_end(self.ctx, &self.absences, &emp.id, start, order_end)?;
        if ends < self.today || ends > self.probation_until {
            return Ok(None);
        }
        Ok(Some(
            Notice::new(
                N::ProbationEnding,
                format!(
                    "Випробування «{}» закінчується {}",
                    emp.name,
                    fmt_date(ends)
                ),
            )
            .into(),
        ))
    }
}

/// The dates of an employee's terms: the records of `payroll.hr` and the card.
struct DatesInForce {
    records: Vec<InfoRecord>,
    card: Option<CatalogItem>,
}

impl DatesInForce {
    fn load(ctx: &ReadCtx<'_>, org: &Id, emp: &Employee) -> Result<Self> {
        Ok(DatesInForce {
            card: ctx.catalog_item_opt(&emp.id)?,
            records: ctx.info_history(HR_REGISTER, Some(org), &[&emp.id.to_string()])?,
        })
    }

    /// The date of the latest record that holds it, else of the card (a damaged value is an error
    /// of its field).
    fn latest(
        &self,
        in_record: FieldId<NaiveDate>,
        on_card: FieldId<NaiveDate>,
    ) -> Result<Option<NaiveDate>> {
        if let Some(date) = recorded(self.records.iter(), in_record)? {
            return Ok(Some(date));
        }
        match &self.card {
            Some(card) => card.data.read(on_card),
            None => Ok(None),
        }
    }
}

/// The notices to the ТЦК not submitted: a warning before the deadline (п. 34 Порядку № 1487) and
/// an error after it (the engine escalates it on «today»). A hire or dismissal is reported within 7
/// days (абз. 5 п. 34). A transfer to another position or a change of the name, the passport or an
/// address is reported «щомісяця до 5 числа» (абз. 14 п. 34), so the last day is the 4th of the
/// next month.
fn tck_notices(ctx: &ReadCtx<'_>, org: &Id, until: NaiveDate) -> Result<Vec<Diagnostic>> {
    let mut out = Vec::new();
    for p in tck_notice::pending(ctx, org, None)? {
        if p.date > until {
            continue;
        }
        let Some(deadline) = p.deadline else {
            continue;
        };
        let what = p.what();
        let sep = if p.order.is_some() { " " } else { ": " };
        let link = match &p.order {
            Some(o) => Link::Document { id: o.id },
            None => Link::Catalog {
                catalog_type: "employee".into(),
                id: p.employee.id,
            },
        };
        let notice = Notice::new(
            N::TckNoticeOverdue,
            format!(
                "Не подано повідомлення ТЦК про «{}»{sep}{what}: строк до {}",
                p.employee.name,
                fmt_date(deadline)
            ),
        )
        .link(link);
        out.push(Diagnostic::from(notice).until(deadline));
    }
    Ok(out)
}

/// A hire in the month without military registration data: no notice to the ТЦК is generated for it
/// (абз. 5 п. 34 Порядку № 1487).
fn hires_without_military_data(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
) -> Result<Vec<Diagnostic>> {
    let hires = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![doc_types::HIRE.into()]),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;
    let f = HireHeader::F;
    let mut out = Vec::new();
    for d in hires {
        let (Some(e), Some(start)) = (d.header.read(f.employee)?, d.header.read(f.start_date)?)
        else {
            continue;
        };
        if Period::of(start) != period {
            continue;
        }
        let Some(emp) = Employee::load_opt(ctx, &e.id())? else {
            continue;
        };
        if let Some(n) = military::military_data_missing(ctx, &emp, start)? {
            out.push(
                n.cause("абз. 2, 5 п. 34 Порядку військового обліку (постанова КМУ № 1487): під час прийняття перевіряють військово-обліковий документ і в семиденний строк з дня наказу подають до ТЦК повідомлення про зміну облікових даних")
                    .link(Link::Document { id: d.id })
                    .into(),
            );
        }
    }
    Ok(out)
}

/// The notices of the vacation schedule that were not given in time.
fn vacation_notices(ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<Vec<Diagnostic>> {
    let today = ctx.today();
    let mut out = Vec::new();
    for r in vacation_schedule::posted_rows(ctx, org, period.year())? {
        let overdue = r.notified_on.is_none()
            && r.notify_by <= period.last_day()
            && r.start > r.notify_by
            && today > r.notify_by
            && today < r.start;
        if !overdue {
            continue;
        }
        out.push(
            Notice::new(
                N::VacationNoticeOverdue,
                format!(
                    "Про відпустку з {} не повідомлено до {} ({}, ч. 11 ст. 10 Закону «Про відпустки»)",
                    fmt_date(r.start),
                    fmt_date(r.notify_by),
                    ctx.repr(&r.employee.to_string())?
                ),
            )
            .link(Link::Document { id: r.doc })
            .into(),
        );
    }
    Ok(out)
}

/// Closing diagnostics of Ф5 for a month (step `payroll.check`).
fn f5(ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<Vec<Diagnostic>> {
    let mut out = military::diagnostics(ctx, org, period)?;
    for a in discipline::actions(ctx, org, None, None)? {
        if a.date > period.last_day() || a.date < period.first_day() {
            continue;
        }
        let doc = ctx.document(&a.doc)?;
        if doc
            .header
            .read(DisciplinaryActionHeader::F.announced_on)?
            .is_none()
        {
            out.push(
                Notice::new(
                    N::DisciplinaryUnannounced,
                    format!(
                        "Стягнення {} від {} ({}) не повідомлено працівникові під розписку (ст. 149 КЗпП)",
                        a.number,
                        fmt_date(a.date),
                        ctx.repr(&a.employee.to_string())?
                    ),
                )
                .link(Link::Document { id: a.doc })
                .into(),
            );
        }
    }
    Ok(out)
}
