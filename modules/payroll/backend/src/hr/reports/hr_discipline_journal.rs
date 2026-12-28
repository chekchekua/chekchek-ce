//! Report `hr.discipline_journal` «Журнал стягнень і заохочень».

use chrono::NaiveDate;
use module_sdk_ledger::kinds::Employee;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Ref, ReportParams, ReportRowValues, TypedRow};

use crate::domain::text::{fmt_amount, fmt_date};
use crate::hr::documents::incentive_order::{self, IncentiveLine};
use crate::hr::queries::discipline::{ActionState, Removal, actions, kind_label};
use crate::hr::reports::common::{OrgParams, check_range, order_text, read_params, repr};

/// The parameters of «Журнал стягнень і заохочень».
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct DisciplineJournalParams {
    #[field(flatten)]
    pub org: OrgParams,
    #[field(label = "З")]
    pub from: NaiveDate,
    #[field(label = "По")]
    pub to: NaiveDate,
    #[field(
        label = "Працівник",
        choice(crate::hr::model::choice::worked_in_range())
    )]
    pub employee: Option<Ref<Employee>>,
}

/// A row of «Журнал стягнень і заохочень»: an order of a disciplinary action, of its removal or
/// an incentive.
#[derive(module_sdk_ledger::typed::ReportRow, Debug, Clone, PartialEq, Default)]
pub struct DisciplineJournalRow {
    #[column(label = "Дата")]
    pub date: Option<NaiveDate>,
    #[column(label = "Наказ")]
    pub document: Option<String>,
    #[column(label = "Вид")]
    pub kind: Option<String>,
    #[column(label = "Працівник")]
    pub name: Option<String>,
    #[column(label = "Зміст")]
    pub content: Option<String>,
    #[column(label = "Діє до")]
    pub valid_to: Option<NaiveDate>,
    #[column(label = "Знято")]
    pub removed: Option<String>,
}

/// `hr.discipline_journal` «Журнал стягнень і заохочень».
pub struct DisciplineJournal;

impl Report for DisciplineJournal {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of("hr.discipline_journal", "Журнал стягнень і заохочень")
            .params(DisciplineJournalParams::field_metas())
            .sortable(false)
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: DisciplineJournalParams = read_params(params)?;
        let org = p.org.id();
        let (from, to) = check_range(p.from, p.to, DisciplineJournalParams::F.to.name())?;
        let employee = p.employee.map(|r| r.id());
        let mut result = ReportResult::new(
            "Журнал стягнень і заохочень",
            format!("{}–{}", fmt_date(from), fmt_date(to)),
            DisciplineJournalRow::columns(),
        );
        let period = from..=to;
        let mut rows = Vec::new();
        for action in actions(ctx, &org, p.employee, None)? {
            if period.contains(&action.date) {
                rows.push(action_line(ctx, &action)?);
            }
            if let Some(removed) = &action.removed
                && period.contains(&removed.date)
            {
                rows.push(removal_line(ctx, &action, removed)?);
            }
        }
        // The rows of «Наказ про заохочення».
        let line = IncentiveLine::F;
        for (order, r) in incentive_order::incentives(ctx, &org, from, to)? {
            if let Some(rewarded) = r.read(line.employee)?.map(|e| e.id())
                && employee.is_none_or(|e| e == rewarded)
            {
                rows.push(incentive_line(ctx, &order, &r, rewarded)?);
            }
        }
        rows.sort_by(|a, b| (a.date, &a.number).cmp(&(b.date, &b.number)));
        result.rows = rows.into_iter().map(JournalLine::into_row).collect();
        Ok(result)
    }
}

/// A row of the journal with the date and the number that order it, and the order it opens.
struct JournalLine {
    date: NaiveDate,
    number: String,
    order: Id,
    row: DisciplineJournalRow,
}

impl JournalLine {
    fn into_row(self) -> ReportRow {
        ReportRow::of(0, &self.row).drill(
            DisciplineJournalRow::F.document,
            Drill::document(self.order),
        )
    }
}

fn action_line(ctx: &ReadCtx<'_>, a: &ActionState) -> Result<JournalLine> {
    let kind = kind_label(&a.kind).to_lowercase();
    Ok(JournalLine {
        date: a.date,
        number: a.number.clone(),
        order: a.doc,
        row: DisciplineJournalRow {
            date: Some(a.date),
            document: Some(format!("{} від {}", a.number, fmt_date(a.date))),
            kind: Some(format!("Стягнення: {kind}")),
            name: Some(repr(ctx, Some(a.employee))?),
            content: Some(a.violation.clone()),
            valid_to: Some(a.valid_to),
            removed: a
                .removed
                .as_ref()
                .map(|r| format!("{} від {}", r.number, fmt_date(r.date))),
        },
    })
}

fn removal_line(ctx: &ReadCtx<'_>, a: &ActionState, removal: &Removal) -> Result<JournalLine> {
    Ok(JournalLine {
        date: removal.date,
        number: removal.number.clone(),
        order: removal.doc,
        row: DisciplineJournalRow {
            date: Some(removal.date),
            document: Some(format!("{} від {}", removal.number, fmt_date(removal.date))),
            kind: Some("Зняття стягнення".into()),
            name: Some(repr(ctx, Some(a.employee))?),
            content: Some(format!(
                "знято стягнення {} від {}",
                a.number,
                fmt_date(a.date)
            )),
            ..DisciplineJournalRow::default()
        },
    })
}

fn incentive_line(
    ctx: &ReadCtx<'_>,
    order: &Document,
    r: &Row,
    employee: Id,
) -> Result<JournalLine> {
    let line = IncentiveLine::F;
    let mut content = vec![r.read_or_default(line.reason)?];
    let amount = r.read_or_default(line.amount)?;
    if amount.is_positive() {
        content.push(fmt_amount(amount));
    }
    content.retain(|part| !part.trim().is_empty());
    let kind = incentive_order::row_kind_label(r)?.to_lowercase();
    Ok(JournalLine {
        date: order.date,
        number: order.number.clone(),
        order: order.id,
        row: DisciplineJournalRow {
            date: Some(order.date),
            document: Some(order_text(order)),
            kind: Some(format!("Заохочення: {kind}")),
            name: Some(repr(ctx, Some(employee))?),
            content: Some(content.join("; ")),
            ..DisciplineJournalRow::default()
        },
    })
}
