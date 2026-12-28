//! Report `hr.staffing` «Штатна розстановка»: division › position › employees on a
//! date.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::kinds::Division;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Ref, ReportParams, ReportRowValues, TypedRow};

use crate::domain::text::{OrBlank, fmt_date};
use crate::hr::documents::staff_schedule::StaffScheduleHeader;
use crate::hr::model::catalogs::employee::EMPLOYMENT_TYPES;
use crate::hr::queries::staffing::{Holder, VacancyRow, free_units, vacancies};
use crate::hr::reports::common::{OrgParams, dec_cell, name, read_params};
use crate::hr::reports::hr_personnel_history;

/// The parameters of «Штатна розстановка».
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct StaffingParams {
    #[field(flatten)]
    pub org: OrgParams,
    #[field(label = "На дату")]
    pub date: NaiveDate,
    #[field(label = "Підрозділ")]
    pub division: Option<Ref<Division>>,
}

/// A row of «Штатна розстановка»: a division (level 0), a position of the staffing table (1) or an
/// employee in it (2), and the totals. Staff units are decimals without trailing zeros («0.5»); a
/// zero amount is left blank.
#[derive(module_sdk_ledger::typed::ReportRow, Debug, Clone, PartialEq, Default)]
pub struct StaffingRow {
    #[column(label = "Підрозділ, посада, працівник")]
    pub name: Option<String>,
    #[column(label = "Код КП")]
    pub classifier_code: Option<String>,
    #[column(label = "Штатних одиниць", kind = "decimal")]
    pub units: Option<String>,
    #[column(label = "Оклад")]
    pub salary: Option<Amount>,
    #[column(label = "Фонд на місяць")]
    pub monthly_fund: Option<Amount>,
    #[column(label = "Зайнято", kind = "decimal")]
    pub occupied: Option<String>,
    #[column(label = "Тимчасово відсутні", kind = "decimal")]
    pub temporarily_absent: Option<String>,
    #[column(label = "Вакантно", kind = "decimal")]
    pub vacant: Option<String>,
    #[column(label = "Табельний номер")]
    pub tab_number: Option<String>,
    #[column(label = "Вид зайнятості")]
    pub employment: Option<String>,
    #[column(label = "Працює з")]
    pub since: Option<NaiveDate>,
}

/// A money cell of a flow column: a zero is left blank (`ReportRow::amount`).
fn flow(a: Amount) -> Option<Amount> {
    (!a.is_zero()).then_some(a)
}

/// The sums of the units and of the monthly fund.
#[derive(Default)]
struct Units {
    units: Decimal,
    occupied: Decimal,
    absent: Decimal,
    vacant: Decimal,
    fund: Amount,
}

impl Units {
    fn add_position(&mut self, r: &VacancyRow) {
        self.units += r.units.value();
        self.occupied += r.occupied.value();
        self.absent += r.temporarily_absent.value();
        self.vacant += free_units(r);
        self.fund += r.monthly_fund;
    }

    fn add(&mut self, other: &Units) {
        self.units += other.units;
        self.occupied += other.occupied;
        self.absent += other.absent;
        self.vacant += other.vacant;
        self.fund += other.fund;
    }

    /// The cells of the units; the fund is printed by the row.
    fn cells(&self) -> StaffingRow {
        StaffingRow {
            units: Some(dec_cell(self.units)),
            occupied: Some(dec_cell(self.occupied)),
            temporarily_absent: Some(dec_cell(self.absent)),
            vacant: Some(dec_cell(self.vacant)),
            ..StaffingRow::default()
        }
    }
}

/// A position with its employees.
fn position_row(ctx: &ReadCtx<'_>, org: Id, r: &VacancyRow) -> Result<ReportRow> {
    let outside = if r.outside {
        " (поза штатним розписом)"
    } else {
        ""
    };
    let position = StaffingRow {
        name: Some(format!(
            "{}{outside}",
            name(ctx, r.position.map(|p| p.id()))?
        )),
        classifier_code: Some(r.classifier_code.clone()),
        units: Some(dec_cell(r.units.value())),
        salary: flow(r.salary),
        monthly_fund: flow(r.monthly_fund),
        occupied: Some(dec_cell(r.occupied.value())),
        temporarily_absent: Some(dec_cell(r.temporarily_absent.value())),
        vacant: Some(dec_cell(r.vacant.value())),
        ..StaffingRow::default()
    };
    let holders = r.holders.iter().map(|h| holder_row(org, h));
    Ok(holders.fold(ReportRow::of(1, &position), ReportRow::child))
}

/// An employee in a position.
fn holder_row(org: Id, h: &Holder) -> ReportRow {
    let state = if h.absent {
        " — тимчасово відсутній"
    } else if h.replaced {
        " — заміщується"
    } else {
        ""
    };
    let holder = StaffingRow {
        name: Some(format!("{}{state}", h.name)),
        tab_number: Some(h.tab_number.clone()),
        occupied: Some(dec_cell(h.rate.value())),
        salary: flow(h.salary),
        employment: Some(
            EMPLOYMENT_TYPES
                .iter()
                .find(|t| t.0 == h.employment)
                // saturate: a contractor of another kind has no name of the employment
                .map_or("", |t| t.1)
                .to_string(),
        ),
        since: h.since,
        ..StaffingRow::default()
    };
    ReportRow::of(2, &holder).drill(
        StaffingRow::F.name,
        hr_personnel_history::drill(org, Ref::new(h.employee)),
    )
}

/// `hr.staffing` «Штатна розстановка»: division › position › employees on a date.
pub struct Staffing;

impl Report for Staffing {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of("hr.staffing", "Штатна розстановка").params(StaffingParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: StaffingParams = read_params(params)?;
        let (org, date) = (p.org.id(), p.date);
        let division = p.division;
        let (doc, rows) = vacancies(ctx, &org, date)?;
        let mut result = ReportResult::new(
            "Штатна розстановка",
            match &doc {
                Some(d) => format!(
                    "на {}; штатний розпис {} з {}",
                    fmt_date(date),
                    d.number,
                    d.header
                        .read(StaffScheduleHeader::F.effective_date)?
                        .map(fmt_date)
                        .or_blank()
                ),
                None => format!("на {}; штатного розпису немає", fmt_date(date)),
            },
            StaffingRow::columns(),
        );
        let mut by_division: BTreeMap<String, Vec<VacancyRow>> = BTreeMap::new();
        for r in rows {
            if division.is_none() || r.division == division {
                by_division
                    .entry(name(ctx, r.division.map(|d| d.id()))?)
                    .or_default()
                    .push(r);
            }
        }

        let mut total = Units::default();
        for (division_name, positions) in by_division {
            let mut units = Units::default();
            let mut children = Vec::new();
            for r in &positions {
                units.add_position(r);
                children.push(position_row(ctx, org, r)?);
            }
            let head = StaffingRow {
                name: Some(division_name),
                monthly_fund: flow(units.fund),
                ..units.cells()
            };
            let group = ReportRow::of(0, &head).style(RowStyle::Group);
            result
                .rows
                .push(children.into_iter().fold(group, ReportRow::child));
            total.add(&units);
        }
        result.totals = StaffingRow {
            // The totals keep a zero fund («0,00»).
            monthly_fund: Some(total.fund),
            ..total.cells()
        }
        .cells();
        Ok(result)
    }
}
