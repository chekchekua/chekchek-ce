//! Report `hr.pfu_labour_records` «Відомості про трудову діяльність для реєстру застрахованих осіб»
//! (ст. 48 КЗпП).

use chrono::NaiveDate;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, ReportRowValues, TypedRow};

use crate::domain::text::fmt_date;
use crate::hr::documents::dismissal::DismissalHeader;
use crate::hr::documents::incentive_order;
use crate::hr::documents::suspension_renewal::renewals;
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::catalogs::person::person_hr;
use crate::hr::model::catalogs::position::classifier_code;
use crate::hr::queries::employment::{AbsenceKind, Absences, Timeline};
use crate::hr::queries::events::{self, HrEventKind};
use crate::hr::registers::payroll_hr::TermsEvent;
use crate::hr::reports::common::{RangeParams, order_text, read_params};

/// A row of the report: a record of the work activity (ст. 48 КЗпП).
#[derive(module_sdk_ledger::typed::ReportRow, Debug, Clone, PartialEq)]
pub struct LabourRecordRow {
    #[column(label = "Дата")]
    pub date: NaiveDate,
    #[column(label = "Запис")]
    pub event: String,
    #[column(label = "Працівник")]
    pub name: String,
    #[column(label = "РНОКПП")]
    pub rnokpp: String,
    #[column(label = "Наказ (номер, дата)")]
    pub order: String,
    #[column(label = "Формулювання")]
    pub wording: String,
    /// «так» / «ні».
    #[column(label = "Паперова трудова книжка")]
    pub paper_book: String,
}

impl LabourRecordRow {
    /// The row with the drill to its order.
    fn report_row(&self, order: Id) -> ReportRow {
        ReportRow::of(0, self).drill(Self::F.order, Drill::document(order))
    }
}

/// `hr.pfu_labour_records` «Відомості про трудову діяльність для реєстру застрахованих осіб».
pub struct PfuLabourRecords;

impl Report for PfuLabourRecords {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(
            "hr.pfu_labour_records",
            "Відомості про трудову діяльність для реєстру застрахованих осіб",
        )
        .params(RangeParams::field_metas())
        .sortable(false)
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: RangeParams = read_params(params)?;
        let org = p.org.id();
        let (from, to) = p.range()?;
        let mut result = ReportResult::new(
            "Відомості про трудову діяльність для реєстру застрахованих осіб",
            format!(
                "{}–{}; для внесення на порталі ПФУ і в паперову трудову книжку на вимогу працівника (ст. 48 КЗпП) — не обмін з ПФУ",
                fmt_date(from),
                fmt_date(to)
            ),
            LabourRecordRow::columns(),
        );
        let mut records = Records {
            ctx,
            org: &org,
            from,
            to,
            rows: Vec::new(),
        };
        records.add_orders()?;
        records.add_suspensions()?;
        records.add_incentives()?;
        result.rows = records.sorted();
        Ok(result)
    }
}

/// The records of the period being collected, each with its date and the number of its order.
struct Records<'a> {
    ctx: &'a ReadCtx<'a>,
    org: &'a Id,
    from: NaiveDate,
    to: NaiveDate,
    rows: Vec<(NaiveDate, String, ReportRow)>,
}

impl Records<'_> {
    fn add(
        &mut self,
        emp: &Employee,
        order: &Document,
        date: NaiveDate,
        event: &str,
        wording: String,
    ) -> Result<()> {
        let paper = person_hr(&emp.person_card(self.ctx)?)?.labor_book_paper == Some(true);
        let row = LabourRecordRow {
            date,
            event: event.to_string(),
            name: emp.name.clone(),
            rnokpp: emp.rnokpp.clone(),
            order: order_text(order),
            wording,
            paper_book: if paper { "так" } else { "ні" }.to_string(),
        };
        self.rows
            .push((date, order.number.clone(), row.report_row(order.id)));
        Ok(())
    }

    /// The hires, the transfers and the dismissals.
    fn add_orders(&mut self) -> Result<()> {
        let ctx = self.ctx;
        for e in events::events(ctx, self.org, self.from, self.to, None, &[])? {
            let (Some(kind), Some(employee)) = (e.event.and_then(HrEventKind::terms), e.employee)
            else {
                continue;
            };
            let Some(emp) = Employee::load_opt(ctx, &employee)? else {
                continue;
            };
            if emp.employment.is_contractor() {
                continue;
            }
            let Some(order) = ctx.document_opt(&e.doc)? else {
                continue;
            };
            let tl = Timeline::load(ctx, self.org, &emp)?;
            let position = || {
                tl.terms_on(e.effective_date)
                    .map(OnDate::into_value)
                    .and_then(|t| t.position)
            };
            match kind {
                TermsEvent::Hire => {
                    let position = position_text(ctx, position().or(emp.position))?;
                    self.add(
                        &emp,
                        &order,
                        e.effective_date,
                        "Прийняття на роботу",
                        format!("Прийнято на посаду {position}"),
                    )?;
                }
                TermsEvent::Transfer => {
                    // A change of salary or rate alone is not a record of work activity.
                    let moved = e
                        .changes
                        .iter()
                        .any(|c| c.field == "position" || c.field == "division");
                    if moved {
                        let position = position_text(ctx, position())?;
                        self.add(
                            &emp,
                            &order,
                            e.effective_date,
                            "Переведення",
                            format!("Переведено на посаду {position}"),
                        )?;
                    }
                }
                TermsEvent::Dismissal => {
                    // The event is on the day after the last working day.
                    let last = dates::prev_day(e.effective_date);
                    let wording = format!("Звільнено: {}", dismissal_text(&order)?);
                    self.add(&emp, &order, last, "Звільнення", wording)?;
                }
            }
        }

        Ok(())
    }

    /// ч. 2 ст. 20 Закону № 2464-VI: the insurer reports both the suspension and the resumption of
    /// an employment contract. These are the start of the suspension and the day after its last day
    /// by the law (`effectiveEnd`, абз. 2 ч. 2 ст. 13 Закону № 2136-IX), with the number and date
    /// of the same order. An early resumption («Відновлення дії трудового договору», абз. 5 ч. 1
    /// ст. 13) is reported as its first day of work, with the order of the renewal.
    fn add_suspensions(&mut self) -> Result<()> {
        let ctx = self.ctx;
        let renewals = renewals(ctx, self.org, None)?;
        let absences = Absences::load(ctx, self.org, None)?;
        for a in absences
            .list
            .iter()
            .filter(|a| a.kind == AbsenceKind::Suspension)
        {
            let Some(emp) = Employee::load_opt(ctx, &a.employee)? else {
                continue;
            };
            let order = ctx.document(&a.doc)?;
            let resumed = dates::next_day(a.to);
            let renewal = renewals
                .iter()
                .find(|r| r.suspension == a.doc && r.resume == resumed)
                .map(|r| ctx.document(&r.doc))
                .transpose()?;
            if self.in_period(a.from) {
                self.add(
                    &emp,
                    &order,
                    a.from,
                    "Призупинення дії трудового договору",
                    "Призупинено дію трудового договору (ст. 13 Закону № 2136-IX)".to_string(),
                )?;
            }
            if self.in_period(resumed) {
                let by = match &renewal {
                    Some(renewal) => renewal,
                    None => &order,
                };
                self.add(
                    &emp,
                    by,
                    resumed,
                    "Поновлення дії трудового договору",
                    "Поновлено дію трудового договору (ст. 13 Закону № 2136-IX)".to_string(),
                )?;
            }
        }

        Ok(())
    }

    /// ч. 3 ст. 48, ст. 144 КЗпП: incentives are entered in the paper labour book on request.
    fn add_incentives(&mut self) -> Result<()> {
        let ctx = self.ctx;
        let line = incentive_order::IncentiveLine::F;
        for (order, r) in incentive_order::incentives(ctx, self.org, self.from, self.to)? {
            let Some(employee) = r.read(line.employee)? else {
                continue;
            };
            let Some(emp) = Employee::load_opt(ctx, &employee.id())? else {
                continue;
            };
            let reason = r.read_or_default(line.reason)?;
            let wording = format!("{} {}", incentive_order::row_kind_label(&r)?, reason.trim());
            self.add(
                &emp,
                &order,
                order.date,
                "Заохочення",
                wording.trim_end().to_string(),
            )?;
        }
        Ok(())
    }

    fn in_period(&self, date: NaiveDate) -> bool {
        self.from <= date && date <= self.to
    }

    /// The rows by the date and the number of the order.
    fn sorted(mut self) -> Vec<ReportRow> {
        self.rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        self.rows.into_iter().map(|(_, _, row)| row).collect()
    }
}

/// A position as a record names it, with its code of the classifier; empty without the card.
fn position_text(ctx: &ReadCtx<'_>, position: Option<Id>) -> Result<String> {
    let item = match position {
        Some(id) => ctx.catalog_item_opt(&id)?,
        None => None,
    };
    let Some(item) = item else {
        return Ok(String::new());
    };
    let code = classifier_code(&item.data)?;
    Ok(if code.is_empty() {
        format!("«{}»", item.name)
    } else {
        format!("«{}» (код КП {code})", item.name)
    })
}

/// The ground of a dismissal: the wording of the law, or the free text of the order.
fn dismissal_text(order: &Document) -> Result<String> {
    let f = DismissalHeader::F;
    let ground = order
        .header
        .read(f.basis_code)?
        .and_then(crate::payroll::termination_text);
    Ok(match ground {
        Some(text) => text.to_string(),
        None => order.header.read_or_default(f.reason)?.trim().to_string(),
    })
}
