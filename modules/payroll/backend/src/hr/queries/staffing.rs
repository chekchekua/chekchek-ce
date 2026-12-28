//! The staffing table in force and the occupancy of its units. The table is in force as a whole
//! from its `effectiveDate` until the next one (`hr.staff_schedule`). The occupancy is not stored:
//! it is computed from the HR orders (`payroll.hr`) every time, so it never disagrees with orders
//! posted retroactively. An employee hired for the time of another's absence (`replacesEmployee`,
//! ст. 23 КЗпП) occupies the unit of the absent one. The control of hires and transfers by the
//! policy `hr.staffScheduleControl` (off / warn / error) works only when a staffing table is in
//! force on the date.

use module_sdk_ledger::kernel::Percent;
use std::collections::{BTreeMap, HashMap};

use crate::hr::rules::notices::HrDocNotice;
use chrono::NaiveDate;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use rust_decimal_macros::dec;
use schemars::JsonSchema;
use serde::Serialize;

use crate::domain::text::fmt_date;
use crate::hr::documents::staff_schedule::*;
use module_sdk_ledger::kinds::{Division, Employee as EmployeeKind};
use module_sdk_ledger::people::position::{Position, PositionData};
use module_sdk_ledger::typed::{AnyDocRef, Ref, TypedRow};

use crate::hr::documents::common::TermsFields;
use crate::hr::documents::hire::HireHeader;
use crate::hr::model::catalogs::employee::{EMPLOYEE, Employee, EmployeeTerms};
use crate::hr::model::policy::{HrPolicy, StaffControl};
use crate::hr::model::work_rate::WorkRate;
use crate::hr::queries::employment::{AbsenceKind, Absences, Timeline};
use crate::hr::registers::hr_staff_schedule::STAFF_REGISTER;
use crate::hr::registers::payroll_hr::{HR_REGISTER, HrTermsRecord};
use crate::hr::registers::record_value;

/// One position of a staffing table.
#[derive(Debug, Clone, PartialEq)]
pub struct StaffRow {
    pub division: Ref<Division>,
    pub position: Ref<Position>,
    pub units: StaffUnits,
    pub salary: Amount,
    pub allowance: Amount,
    pub allowance_percent: Percent,
}

impl StaffRow {
    /// `units × (salary + allowance + salary × allowancePercent / 100)`, to the kopeck.
    pub fn monthly_fund(&self) -> Amount {
        Amount::new(
            self.units.value()
                * (self.salary.decimal()
                    + self.allowance.decimal()
                    + self.salary.decimal() * self.allowance_percent.value() / dec!(100)),
        )
    }
}

pub(crate) fn read_rows(doc: &Document) -> Result<Vec<StaffRow>> {
    let mut out = Vec::new();
    let f = StaffUnitRow::F;
    for r in doc.rows(T_UNITS) {
        let (Some(division), Some(position)) = (r.read(f.division)?, r.read(f.position)?) else {
            continue;
        };
        out.push(StaffRow {
            division,
            position,
            units: r.read_or_default(f.units)?,
            salary: r.read_or_default(f.salary)?,
            allowance: r.read_or_default(f.allowance)?,
            allowance_percent: r.read_or_default(f.allowance_percent)?,
        });
    }
    Ok(out)
}

/// The staffing table in force on a date: the document and its positions.
pub fn current(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    date: NaiveDate,
) -> Result<Option<(Document, Vec<StaffRow>)>> {
    current_excluding(ctx, org, date, None)
}

pub(crate) fn current_excluding(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    date: NaiveDate,
    exclude: Option<AnyDocRef>,
) -> Result<Option<(Document, Vec<StaffRow>)>> {
    let records = ctx.info_history(STAFF_REGISTER, Some(org), &["ORG"])?;
    let Some(rec) = records
        .iter()
        .filter(|r| r.period <= date && exclude.is_none_or(|x| r.recorder != Some(x.id())))
        .max_by_key(|r| r.period)
    else {
        return Ok(None);
    };
    let Some(doc_id) = rec.recorder else {
        return Ok(None);
    };
    let doc = ctx.document(&doc_id)?;
    let rows = read_rows(&doc)?;
    Ok(Some((doc, rows)))
}

/// Who occupies a position on a date.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "HrStaffingHolder")]
pub struct Holder {
    pub employee: Id,
    pub name: String,
    pub tab_number: String,
    // In JSON the work rate is a decimal.
    #[serde(serialize_with = "rate_decimal")]
    #[schemars(with = "Decimal")]
    pub rate: WorkRate,
    pub salary: Amount,
    pub employment: String,
    pub since: Option<NaiveDate>,
    /// Absent long-term (maternity, child care, suspension, mobilization) without a substitute.
    pub absent: bool,
    /// Replaced by another employee (does not occupy the unit).
    pub replaced: bool,
}

/// A position of a division: where a unit of the staffing table and its holders meet. A card that
/// names no division or no position still has its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub division: Option<Ref<Division>>,
    pub position: Option<Ref<Position>>,
}

impl Place {
    /// The place of a row of the staffing table, which names both.
    pub fn of(division: Ref<Division>, position: Ref<Position>) -> Self {
        Place {
            division: Some(division),
            position: Some(position),
        }
    }
}

/// Occupancy of the positions of an organization on a date.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Occupancy {
    pub by_position: BTreeMap<Place, Vec<Holder>>,
}

impl Occupancy {
    pub fn occupied(&self, place: Place) -> Decimal {
        self.by_position
            .get(&place)
            .map(|v| {
                v.iter()
                    .filter(|h| !h.replaced)
                    .map(|h| h.rate.value())
                    .sum()
            })
            // saturate: a position that nobody holds occupies nothing
            .unwrap_or_default()
    }

    pub fn temporarily_absent(&self, place: Place) -> Decimal {
        self.by_position
            .get(&place)
            .map(|v| v.iter().filter(|h| h.absent).map(|h| h.rate.value()).sum())
            // saturate: a position that nobody holds occupies nothing
            .unwrap_or_default()
    }
}

/// Long absences whose unit a substitute may take (ст. 23 КЗпП).
fn long_absence(k: AbsenceKind) -> bool {
    matches!(
        k,
        AbsenceKind::Maternity
            | AbsenceKind::ChildCare
            | AbsenceKind::Suspension
            | AbsenceKind::Mobilization
            | AbsenceKind::MilitaryAverage
    )
}

/// The employee another record replaces: the card field, else the latest hire order.
pub fn replaces_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    emp: &CatalogItem,
) -> Result<Option<Id>> {
    if let Some(r) = emp.data.read(EmployeeTerms::F.replaces_employee)? {
        return Ok(Some(r.id()));
    }
    let recs = ctx.info_history(HR_REGISTER, Some(org), &[&emp.id.to_string()])?;
    // The latest record that names one (a damaged value is the error of the field).
    for r in recs.iter().rev() {
        if let Some(e) = record_value(r)?.read(HrTermsRecord::F.replaces_employee)? {
            return Ok(Some(e.id()));
        }
    }
    Ok(None)
}

/// Occupancy on a date, optionally without one employee (the one being hired or transferred).
pub fn occupancy(
    ctx: &dyn PostingReads,
    org: &Id,
    date: NaiveDate,
    without: Option<Ref<EmployeeKind>>,
) -> Result<Occupancy> {
    let absences = Absences::load(ctx, org, None)?;
    let items = ctx.catalog_items(EMPLOYEE, Some(org))?;
    let mut holders: Vec<(Place, Holder)> = Vec::new();
    let mut substitutes: HashMap<Id, Id> = HashMap::new();
    for item in &items {
        if without.is_some_and(|w| w.id() == item.id) {
            continue;
        }
        let emp = Employee::from_item(item)?;
        if emp.employment.is_contractor() {
            continue;
        }
        let tl = Timeline::load(ctx, org, &emp)?;
        let Some(terms) = tl.terms_on(date).map(OnDate::into_value) else {
            continue;
        };
        if let Some(r) = replaces_of(ctx, org, item)? {
            substitutes.insert(r, emp.id);
        }
        let absent = absences
            .of(&emp.id)
            .any(|a| long_absence(a.kind) && a.from <= date && date <= a.to);
        holders.push((
            Place {
                division: terms.division.or(emp.division).map(Ref::new),
                position: terms.position.or(emp.position).map(Ref::new),
            },
            Holder {
                employee: emp.id,
                name: emp.name.clone(),
                tab_number: emp.code.clone(),
                rate: terms.rate,
                salary: terms.salary,
                employment: emp.employment.code().to_string(),
                since: tl.employment_start(date),
                absent,
                replaced: false,
            },
        ));
    }
    let mut out = Occupancy::default();
    for (place, mut h) in holders {
        if h.absent && substitutes.contains_key(&h.employee) {
            h.replaced = true;
            h.absent = false;
        }
        out.by_position.entry(place).or_default().push(h);
    }

    Ok(out)
}

/// One position of `hr.staffing.get` / the report `hr.staffing`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VacancyRow {
    pub division: Option<Ref<Division>>,
    pub position: Option<Ref<Position>>,
    pub classifier_code: String,
    #[serde(serialize_with = "units_decimal")]
    pub units: StaffUnits,
    pub salary: Amount,
    pub monthly_fund: Amount,
    #[serde(serialize_with = "units_decimal")]
    pub occupied: StaffUnits,
    #[serde(serialize_with = "units_decimal")]
    pub temporarily_absent: StaffUnits,
    /// `units − occupied` for a position of the table (negative if more is occupied than the
    /// units); zero for a position outside the table.
    #[serde(serialize_with = "units_decimal")]
    pub vacant: StaffUnits,
    #[serde(skip)]
    pub holders: Vec<Holder>,
    /// The position is not in the staffing table (occupied outside it).
    pub outside: bool,
}

impl VacancyRow {
    pub fn place(&self) -> Place {
        Place {
            division: self.division,
            position: self.position,
        }
    }
}

/// The free units of a row for the totals. A vacancy is never negative, so an overstaffed position
/// does not offset a vacancy of another one, and positions outside the table add nothing.
pub fn free_units(r: &VacancyRow) -> Decimal {
    (r.vacant.max(StaffUnits::new(Decimal::ZERO))).value()
}

/// Positions of the staffing table in force with their occupancy, plus positions occupied
/// outside the table (`outside`).
pub fn vacancies(
    ctx: &ReadCtx<'_>,
    org: &Id,
    date: NaiveDate,
) -> Result<(Option<Document>, Vec<VacancyRow>)> {
    let table = current(ctx, org, date)?;
    let occ = occupancy(ctx, org, date, None)?;
    let code_of = |p: Ref<Position>| -> Result<String> {
        let Some(i) = ctx.catalog_item_opt(&p.id())? else {
            return Ok(String::new());
        };
        i.data.read_or_default(PositionData::F.classifier_code)
    };
    let mut out = Vec::new();
    let mut listed = Vec::new();
    let doc = match table {
        Some((doc, rows)) => {
            for r in rows {
                let place = Place::of(r.division, r.position);
                listed.push(place);
                let occupied = occ.occupied(place);
                out.push(VacancyRow {
                    division: place.division,
                    position: place.position,
                    classifier_code: code_of(r.position)?,
                    units: r.units,
                    salary: r.salary,
                    monthly_fund: r.monthly_fund(),
                    occupied: StaffUnits::new(occupied),
                    temporarily_absent: StaffUnits::new(occ.temporarily_absent(place)),
                    vacant: StaffUnits::new(r.units.value() - occupied),
                    // saturate: a position that nobody holds has no holders
                    holders: occ.by_position.get(&place).cloned().unwrap_or_default(),
                    outside: false,
                });
            }
            Some(doc)
        }
        None => None,
    };
    for (&place, holders) in &occ.by_position {
        if listed.contains(&place) {
            continue;
        }
        let occupied = occ.occupied(place);
        out.push(VacancyRow {
            division: place.division,
            position: place.position,
            // saturate: a holder without a position has no code of a profession
            classifier_code: place.position.map(code_of).transpose()?.unwrap_or_default(),
            units: StaffUnits::new(Decimal::ZERO),
            salary: Amount::ZERO,
            monthly_fund: Amount::ZERO,
            occupied: StaffUnits::new(occupied),
            temporarily_absent: StaffUnits::new(occ.temporarily_absent(place)),
            // A position outside the table has no units and hence no vacancy: the excess is
            // `occupied` (diagnostic `staff_over`), not a negative vacancy.
            vacant: StaffUnits::new(Decimal::ZERO),
            holders: holders.clone(),
            outside: true,
        });
    }

    Ok((doc, out))
}

/// The name of the card `id`; «—» if there is no such card.
pub(crate) fn name_of(ctx: &dyn module_sdk_ledger::BoundedReads, id: Id) -> Result<String> {
    Ok(match ctx.catalog_item_opt(&id)? {
        Some(item) => item.name,
        None => "—".into(),
    })
}

pub(crate) fn dec_text(d: Decimal) -> String {
    let s = d.normalize().to_string();
    s.replace('.', ",")
}

/// The message of the staffing control for taking `rate` of a position on a date,
/// `None` when the position fits or no staffing table is in force.
#[expect(
    clippy::too_many_arguments,
    reason = "the fields of the order being checked"
)]
pub fn control_message(
    ctx: &dyn module_sdk_ledger::PostingReads,
    org: &Id,
    date: NaiveDate,
    division: Option<Ref<Division>>,
    position: Option<Ref<Position>>,
    rate: Decimal,
    employee: Option<Ref<EmployeeKind>>,
    replaces: Option<Ref<EmployeeKind>>,
) -> Result<Option<String>> {
    if ctx.app().document_meta(STAFF_SCHEDULE).is_none() {
        return Ok(None);
    }
    let Some((_, rows)) = current(ctx, org, date)? else {
        return Ok(None);
    };
    let Some(division) = division else {
        return Ok(Some(format!(
            "На {} діє штатний розпис: вкажіть підрозділ, щоб перевірити вільні штатні одиниці",
            fmt_date(date)
        )));
    };
    let Some(position) = position else {
        return Ok(None);
    };
    let Some(row) = rows
        .iter()
        .find(|r| r.division == division && r.position == position)
    else {
        return Ok(Some(format!(
            "Посади «{}» немає в штатному розписі підрозділу «{}» на {}",
            name_of(ctx, position.id())?,
            name_of(ctx, division.id())?,
            fmt_date(date)
        )));
    };
    let place = Place::of(division, position);
    let mut occ = occupancy(ctx, org, date, employee)?;

    // The hire of a substitute (ст. 23 КЗпП) takes the absent employee's unit.
    if let Some(r) = replaces
        && let Some(holders) = occ.by_position.get_mut(&place)
    {
        for h in holders
            .iter_mut()
            .filter(|h| h.employee == r.id() && h.absent)
        {
            h.replaced = true;
            h.absent = false;
        }
    }
    let vacant = row.units.value() - occ.occupied(place);
    if vacant < rate {
        return Ok(Some(format!(
            "На посаді «{}» у підрозділі «{}» на {} вільно {} ставки, а приймається {}",
            name_of(ctx, position.id())?,
            name_of(ctx, division.id())?,
            fmt_date(date),
            dec_text(vacant.max(Decimal::ZERO)),
            dec_text(rate)
        )));
    }

    Ok(None)
}

/// The staffing control of a document field: the policy sends the message to errors (`error`) or
/// warnings (`warn`).
pub fn control(
    ctx: &dyn module_sdk_ledger::PostingReads,
    doc: &Document,
    date: NaiveDate,
    employee: Option<Ref<EmployeeKind>>,
    errors: Option<&mut Vec<FieldError>>,
    warnings: Option<&mut Vec<Notice>>,
) -> Result<()> {
    let policy = HrPolicy::for_org(ctx, &doc.org, date)?;

    // The policy decides: a warning becomes the notice `hr.staff_control`, an error becomes a field
    // error of the order's invariants.
    let (errors, warnings) = match policy.staff_schedule_control {
        StaffControl::Off => return Ok(()),
        StaffControl::Warn => (None, warnings),
        StaffControl::Error => (errors, None),
    };
    if errors.is_none() && warnings.is_none() {
        return Ok(());
    }

    // The terms of a hire or a transfer (they have the same keys).
    let t = TermsFields::F;
    let rate = doc
        .header
        .read(t.work_rate)?
        // saturate: an order that names no rate is for the full one, as its print says
        .unwrap_or(WorkRate::FULL)
        .value();
    let mut division = doc.header.read(t.division)?;
    if division.is_none()
        && let Some(e) = employee
    {
        division = Employee::load_opt(ctx, &e.id())?
            .and_then(|e| e.division)
            .map(Ref::new);
    }
    if let Some(m) = control_message(
        ctx,
        &doc.org,
        date,
        division,
        doc.header.read(t.position)?,
        rate,
        employee,
        doc.header.read(HireHeader::F.replaces_employee)?,
    )? {
        let e = FieldError::new(t.position.name(), m);
        match (errors, warnings) {
            (Some(errors), _) => errors.push(e),
            (None, Some(warnings)) => warnings.push(Notice::on(HrDocNotice::StaffControl, e)),
            (None, None) => {}
        }
    }

    Ok(())
}

/// A work rate in the JSON of a row: its decimal, as the field was written before it was typed.
fn rate_decimal<S: serde::Serializer>(
    rate: &WorkRate,
    s: S,
) -> std::result::Result<S::Ok, S::Error> {
    serde::Serialize::serialize(&rate.value(), s)
}

/// Writes staff units in the JSON of a row as a decimal, not as [`StaffUnits`]' own text.
fn units_decimal<S: serde::Serializer>(
    units: &StaffUnits,
    s: S,
) -> std::result::Result<S::Ok, S::Error> {
    serde::Serialize::serialize(&units.value(), s)
}
