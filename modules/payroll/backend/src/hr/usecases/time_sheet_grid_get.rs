//! `hr.timeSheetGrid.get {doc} | {org, period, division?}`: the «працівники × дні місяця» grid of
//! the «Табель» screen: the days with working / holiday marks and the norm; every employee with the
//! schedule, rate, norm, the cells by day and the totals; and the П-5 codes. With `doc` it takes
//! the saved timesheet (its id) or a body not yet saved (`{doc: {…}}`, as `hr.timeSheet.fill`
//! returns it): the employees of the document (its rows and cells) with its cells, in `deviations`
//! mode completed from the schedule. With `{org, period}` it returns the cells `hr.timeSheet.fill`
//! would make.
//!
//! The rows of the grid are the employees of the document, never those of an earlier load: after
//! «Заповнити» the client requests the grid of the filled body, so the grid shows and saves every
//! employee the fill added.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::usecase::Access;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Map;

use module_sdk_ledger::usecase::meta_schema::document_envelope;
use module_sdk_ledger::usecase::{DocInput, InputCtx, Validate};

use crate::hr::documents::time_sheet::cells::{Cell, Planner, effective_cells, totals};
use crate::hr::documents::time_sheet::staff;
use crate::hr::documents::time_sheet::{TIMESHEET_DOC, TimeSheet, TimesheetHeader};
use crate::hr::model::calendar::days;
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::catalogs::time_code;
use crate::hr::queries::employment::Timeline;

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct TimesheetMatrixRef {
        doc: "uuid",
        org: "uuid",
        period: "period",
        division: "uuid",
    }
}

/// `{doc: <id>} | {org, period, division?}`, or `{doc: <body>}` for a timesheet not yet saved.
#[derive(Debug)]
pub enum TimesheetMatrixInput {
    Ref(TimesheetMatrixRef),
    Body(Box<Document>),
}

impl Validate for TimesheetMatrixInput {
    fn validate(data: Value, ctx: &InputCtx<'_>) -> Result<Self> {
        if !data.get("doc").is_some_and(Value::is_object) {
            return <TimesheetMatrixRef as Validate>::validate(data, ctx).map(Self::Ref);
        }
        let input = <DocInput as Validate>::validate(data, ctx)?;
        if !input.pending_errors().is_empty() {
            return Err(Error::Validation {
                messages: input.pending_errors().to_vec(),
            });
        }
        Ok(Self::Body(Box::new(input.doc)))
    }

    fn schema() -> Value {
        let mut schema = <TimesheetMatrixRef as Validate>::schema();
        if let Some(m) = schema.as_object_mut() {
            // `doc`: the id of a saved timesheet or its body (`{"or": ["uuid", {…}]}`)
            let body = Map::from_iter([(
                "nested_object".to_string(),
                Value::Object(document_envelope()),
            )]);
            let either = Value::Array(vec![Value::String("uuid".into()), Value::Object(body)]);
            m.insert(
                "doc".into(),
                Value::Object(Map::from_iter([("or".to_string(), either)])),
            );
        }
        schema
    }
}

/// The timesheet as a grid: the days of the month, the employees' cells by day, the norms and
/// totals, and the П-5 codes.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[schemars(rename = "HrTimesheetMatrix")]
pub struct Matrix {
    pub period: Period,
    pub division: Option<Id>,
    pub days: Vec<MatrixDay>,
    pub employees: Vec<MatrixEmployee>,
    pub codes: Vec<MatrixCode>,
}

/// A day of the month according to the production calendar and the default schedule.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "HrTimesheetDay")]
pub struct MatrixDay {
    pub date: NaiveDate,
    pub day: u32,
    /// 1 — Monday … 7 — Sunday.
    pub weekday: u32,
    pub working: bool,
    pub holiday: bool,
    pub norm_hours: String,
}

/// A day's mark: the П-5 code and the hours.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[schemars(rename = "HrTimesheetCell")]
pub struct MatrixCell {
    pub code: String,
    pub hours: Option<String>,
    /// The posted document the mark came from (vacation, sick leave, extra work).
    pub source: Option<Id>,
    pub manual: bool,
}

/// The work schedule of an employee at the end of the month.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[schemars(rename = "HrTimesheetSchedule")]
pub struct MatrixSchedule {
    /// `null` means the built-in five-day, 40-hour week.
    pub id: Option<Id>,
    pub code: String,
    pub name: String,
}

/// An employee's totals for the month (hours as decimal text).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "HrTimesheetTotals")]
pub struct MatrixTotals {
    pub worked_days: u32,
    pub worked_hours: String,
    pub evening_hours: String,
    pub night_hours: String,
    pub overtime_hours: String,
    pub weekend_hours: String,
    /// Days by absence code.
    pub absences: BTreeMap<String, u32>,
}

/// An employee of the grid with the cells by day (`"01"` … `"31"`).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "HrTimesheetEmployee")]
pub struct MatrixEmployee {
    pub employee: Id,
    pub name: String,
    pub tab_number: String,
    pub position: Option<Id>,
    #[serde(rename = "position$")]
    pub position_name: Option<String>,
    pub schedule: MatrixSchedule,
    pub rate: Option<String>,
    pub norm_days: u32,
    pub norm_hours: String,
    pub cells: BTreeMap<String, Vec<MatrixCell>>,
    pub totals: MatrixTotals,
}

/// A code of the timesheet П-5.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "HrTimesheetCode")]
pub struct MatrixCode {
    pub code: String,
    pub digit_code: String,
    pub group: String,
    pub name: String,
    pub presence: bool,
    pub add_on: bool,
}

pub struct TimeSheetGridGet;

fn dec(d: Decimal) -> String {
    d.round_dp_with_strategy(2, module_sdk_ledger::kernel::ROUNDING)
        .normalize()
        .to_string()
}

impl Query for TimeSheetGridGet {
    const NAME: &'static str = "hr.timeSheetGrid.get";
    /// An API method without a screen (the timesheet form shows the same figures as `matrixInfo`):
    /// whoever can read timesheets can read their grid.
    const ACCESS: Access = Access::doc::<TimeSheet>(DocAction::Read);
    const DESCRIPTION: &'static str = "Сітка табеля «працівники × дні місяця»: дні з нормою, працівники з графіком, клітинки за днями, підсумки, коди П-5";
    const LABELS: &'static [(&'static str, &'static str)] = &[
        ("doc", "Табель"),
        ("period", "Місяць"),
        ("division", "Підрозділ"),
    ];
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = TimesheetMatrixInput;
    type Output = Matrix;
    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: TimesheetMatrixInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<Matrix> {
        let sheet = SheetSource::of(input, ctx)?;
        let planner = Planner::load(ctx, &sheet.org, sheet.period)?;
        let staff = match &sheet.document {
            Some(document) => document.staff(ctx, &sheet.org)?,
            None => planner.employees(sheet.period, sheet.division)?,
        };
        let cells = match sheet.document {
            Some(document) => document.cells,
            None => planner.month(sheet.period, &staff),
        };

        let mut employees = Vec::new();
        for (emp, tl) in &staff {
            let mine: Vec<&Cell> = cells.iter().filter(|c| c.employee == emp.id).collect();
            employees.push(matrix_employee(
                ctx,
                &planner,
                sheet.period,
                emp,
                tl,
                &mine,
            )?);
        }
        Ok(Matrix {
            period: sheet.period,
            division: sheet.division,
            days: matrix_days(&planner, sheet.period),
            employees,
            codes: matrix_codes(),
        })
    }
}

/// What the grid is made of: the month of an organization, and the timesheet when there is one.
struct SheetSource {
    org: Id,
    period: Period,
    division: Option<Id>,
    /// None: the cells of the month by the schedule, as «Заповнити» would make them.
    document: Option<SheetCells>,
}

/// The employees of a timesheet (its rows, then those that have only cells) and its cells.
struct SheetCells {
    employees: Vec<Id>,
    cells: Vec<Cell>,
}

impl SheetSource {
    fn of(input: TimesheetMatrixInput, ctx: &module_sdk_ledger::ReadCtx<'_>) -> Result<Self> {
        match input {
            TimesheetMatrixInput::Body(doc) => Self::of_document(ctx, &doc),
            TimesheetMatrixInput::Ref(TimesheetMatrixRef { doc: Some(id), .. }) => {
                let doc = ctx
                    .document_opt(&id)?
                    .ok_or_else(|| Error::field("doc", "Табель не знайдено"))?;
                Self::of_document(ctx, &doc)
            }
            TimesheetMatrixInput::Ref(month) => Self::of_month(month),
        }
    }

    fn of_document(ctx: &module_sdk_ledger::ReadCtx<'_>, doc: &Document) -> Result<Self> {
        if doc.doc_type != TIMESHEET_DOC {
            return Err(Error::field("doc", "Документ не є табелем"));
        }
        let h = TimesheetHeader::F;
        let period = doc
            .header
            .read(h.period)?
            .ok_or_else(|| Error::field("doc", "У табелі не заповнено місяць"))?;
        let cells = effective_cells(ctx, doc)?;
        Ok(SheetSource {
            org: doc.org,
            period,
            document: Some(SheetCells {
                employees: staff::employees(doc)?,
                cells,
            }),
            division: doc.header.read(h.division)?.map(|r| r.id()),
        })
    }

    fn of_month(input: TimesheetMatrixRef) -> Result<Self> {
        let missing =
            |field| FieldError::new(field, "Вкажіть табель (doc) або організацію і місяць");
        match (input.org, input.period) {
            (Some(org), Some(period)) => Ok(SheetSource {
                org: *org,
                period: *period,
                division: input.division.map(|d| *d),
                document: None,
            }),
            (org, period) => {
                let mut messages = Vec::new();
                if org.is_none() {
                    messages.push(missing("org"));
                }
                if period.is_none() {
                    messages.push(missing("period"));
                }
                Err(Error::Validation { messages })
            }
        }
    }
}

impl SheetCells {
    /// The cards of the employees with their terms. A card that is gone or does not read is an
    /// error: the grid never leaves an employee of the timesheet out.
    fn staff(
        &self,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
        org: &Id,
    ) -> Result<Vec<(Employee, Timeline)>> {
        let mut out = Vec::new();
        for id in &self.employees {
            let emp = Employee::load(ctx, id)?;
            let tl = Timeline::load(ctx, org, &emp)?;
            out.push((emp, tl));
        }
        Ok(out)
    }
}

/// The days of the month: a day of the grid is a column of the document matrix (`matrixInfo`).
fn matrix_days(planner: &Planner<'_>, period: Period) -> Vec<MatrixDay> {
    days(period.first_day(), period.last_day())
        .map(|d| {
            let info = planner.day_info(d);
            MatrixDay {
                date: d,
                day: d.day(),
                weekday: d.weekday().number_from_monday(),
                working: info.working,
                holiday: info.holiday,
                norm_hours: dec(info.norm.value()),
            }
        })
        .collect()
}

/// The row of an employee: the terms and the schedule at the end of the month (the last terms of
/// one dismissed in it), the norm, the cells by day and their totals.
fn matrix_employee(
    ctx: &module_sdk_ledger::ReadCtx<'_>,
    planner: &Planner<'_>,
    period: Period,
    emp: &Employee,
    tl: &Timeline,
    cells: &[&Cell],
) -> Result<MatrixEmployee> {
    let last_day = period.last_day();
    let terms = tl
        .terms_on(last_day)
        .map(OnDate::into_value)
        .or_else(|| tl.last_terms(last_day).map(OnDate::into_value));
    let position = terms.and_then(|t| t.position).or(emp.position);
    let schedule = planner.schedules().of(emp, tl, last_day);
    let norm = planner.norm(emp, tl, period);
    Ok(MatrixEmployee {
        employee: emp.id,
        name: emp.name.clone(),
        tab_number: emp.code.clone(),
        position,
        position_name: position.map(|p| ctx.repr(&p.to_string())).transpose()?,
        schedule: MatrixSchedule {
            id: schedule.id,
            code: schedule.code.clone(),
            name: schedule.name.clone(),
        },
        rate: terms.map(|t| t.rate.value().normalize().to_string()),
        norm_days: norm.days,
        norm_hours: dec(norm.hours.value()),
        cells: cells_by_day(cells),
        totals: matrix_totals(cells),
    })
}

fn cells_by_day(cells: &[&Cell]) -> BTreeMap<String, Vec<MatrixCell>> {
    let mut by_day: BTreeMap<String, Vec<MatrixCell>> = BTreeMap::new();
    for c in cells {
        by_day
            .entry(format!("{:02}", c.date.day()))
            .or_default()
            .push(MatrixCell {
                code: c.code.clone(),
                hours: c.hours.map(|h| dec(h.value())),
                source: c.source,
                manual: c.manual,
            });
    }
    by_day
}

fn matrix_totals(cells: &[&Cell]) -> MatrixTotals {
    let t = totals(cells);
    MatrixTotals {
        worked_days: t.worked_days,
        worked_hours: dec(t.worked_hours.value()),
        evening_hours: dec(t.evening.value()),
        night_hours: dec(t.night.value()),
        overtime_hours: dec(t.overtime.value()),
        weekend_hours: dec(t.weekend.value()),
        absences: t.absences,
    }
}

fn matrix_codes() -> Vec<MatrixCode> {
    time_code::CODES
        .iter()
        .map(|c| MatrixCode {
            code: c.letter.to_string(),
            digit_code: c.digit.to_string(),
            group: c.group.code().to_string(),
            name: c.name.to_string(),
            presence: c.presence,
            add_on: c.add_on,
        })
        .collect()
}
