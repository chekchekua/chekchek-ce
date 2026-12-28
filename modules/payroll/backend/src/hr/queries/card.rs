//! The personal file of an employee («Особова справа», `hr.personalCard.get`, the length of
//! service) and the data of the personal card П-2 (типова форма № П-2, наказ Держкомстату і
//! Міноборони від 25.12.2009 № 495/656).
//!
//! Length of service: the periods of the person's `tenure` table (insurance / general) are united
//! with the employment periods in the organizations of the database, overlaps counted once, in
//! years, months and days: full years, then full months, then the remaining days (правило ПФУ «30
//! днів = місяць, 12 місяців = рік», unverified). The percentage of sick pay follows пп. 1–4 ч. 1
//! ст. 17 Закону № 1105-XIV, with the bands of the norm `payroll.sick_pay_scale` on the date: 50 %
//! «до трьох років», 60 % «від трьох до п'яти», 70 % «від п'яти до восьми», 100 % «понад вісім»;
//! exactly 3 and 5 years give the higher percentage, and exactly 8 gives 70 %.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use module_sdk_ledger::kernel::Months;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kernel::format_date_ua;
use module_sdk_ledger::kernel::parse_date;
use module_sdk_ledger::prelude::*;
use schemars::JsonSchema;
use serde::Serialize;

use crate::domain::text::{OrBlank, fmt_date};
use module_sdk_ledger::info::InfoRecord;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::people::person::Person;
use module_sdk_ledger::typed::{FieldEnum, Kind, Ref, TypedRow};

use crate::hr::model::catalogs::employee::{ContractKind, EMPLOYEE, Employee};
use crate::hr::model::catalogs::person::{self, TENURE, TenureRow};
use crate::hr::model::catalogs::table_rows;
use crate::hr::queries::employment::{Absences, Timeline};
use crate::hr::queries::probation::probation_end;
use crate::hr::queries::{events, vacation_rights};
use crate::hr::registers::payroll_hr::{HR_REGISTER, HrTermsRecord};

/// The personal file of an employee on a date (`hr.personalCard.get`, the data of the personal card
/// П-2).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[schemars(rename = "HrPersonalCard")]
pub struct PersonalCard {
    pub employee: CardEmployee,
    /// The card of the natural person (its fields as `meta.catalogTypes` describes `person`) with
    /// its `name`; every employee has one.
    pub person: Value,
    /// The employment terms in force on the date (or the last ones).
    pub terms: Option<CardTerms>,
    /// The personnel events of the employee.
    pub history: Vec<crate::hr::queries::events::HrEvent>,
    /// The vacation rights by working years.
    pub vacations: crate::hr::queries::vacation_rights::Rights,
    /// Absences in the year of the date.
    pub absences: Vec<CardAbsence>,
    /// The military registration row of the person card in force on the date.
    pub military: Option<Value>,
    /// The person's tenure on the date.
    pub tenure: Tenure,
    /// The end dates of a fixed-term contract and of the probation.
    pub deadlines: Vec<CardDeadline>,
}

/// The employee record of the personal file.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "HrPersonalCardEmployee")]
pub struct CardEmployee {
    pub id: Id,
    pub name: String,
    pub tab_number: String,
    pub rnokpp: String,
    /// `MAIN`, `INTERNAL_COMBO`, `EXTERNAL_COMBO`, `GPH`, `GIG`.
    pub employment: String,
    #[serde(rename = "employment$")]
    pub employment_name: String,
    pub hire_date: Option<NaiveDate>,
    pub dismissal_date: Option<NaiveDate>,
    /// The kind of the labour contract of the last personnel order (or of the card).
    pub contract_kind: Value,
    #[serde(rename = "contractKind$")]
    pub contract_kind_name: String,
    pub contract_end: Value,
    pub probation_end: Value,
    /// The natural person of the record.
    pub person: Id,
}

/// The employment terms of the personal file.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[schemars(rename = "HrPersonalCardTerms")]
pub struct CardTerms {
    pub division: Option<Id>,
    #[serde(rename = "division$")]
    pub division_name: Option<String>,
    pub position: Option<Id>,
    #[serde(rename = "position$")]
    pub position_name: Option<String>,
    pub salary: Amount,
    pub rate: String,
    pub schedule: Option<Id>,
}

/// An absence in the personal file (vacations, sick leaves, suspensions, business trips).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[schemars(rename = "HrPersonalCardAbsence")]
pub struct CardAbsence {
    pub doc: Id,
    pub number: String,
    pub kind: String,
    pub from: NaiveDate,
    pub to: NaiveDate,
}

/// A deadline in the personal file.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[schemars(rename = "HrPersonalCardDeadline")]
pub struct CardDeadline {
    /// `contract`, `probation`.
    pub kind: String,
    pub date: NaiveDate,
    pub label: String,
}

/// A stage in years, months and days.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, JsonSchema)]
#[schemars(rename = "HrTenureYmd")]
pub struct Ymd {
    pub years: i64,
    pub months: i64,
    pub days: i64,
}

impl Ymd {
    pub fn text(&self) -> String {
        format!("{} р. {} міс. {} дн.", self.years, self.months, self.days)
    }

    /// Whole years as a decimal fraction (for the bands of ст. 17).
    fn at_least_years(&self, y: i64) -> bool {
        self.years >= y
    }
}

/// The calendar span of one period in years, months and days (`to` inclusive).
fn span(from: NaiveDate, to: NaiveDate) -> (i64, i64, i64) {
    let end = dates::next_day(to);
    let mut months = i64::from(Period::of(from).months_until(Period::of(end)));
    if end.day() < from.day() {
        months -= 1;
    }
    // saturate: the count of months between two dates of the calendar is within it, so the date
    // exists
    let anchor = Months::of_count(months).after(from).unwrap_or(from);
    let days = (end - anchor).num_days();
    (months / 12, months % 12, days)
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "HrTenurePeriod")]
pub struct TenurePeriod {
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// `card`: the person's table; `employment`: an employment in the database.
    #[serde(rename = "source")]
    #[schemars(with = "String")]
    pub origin: TenureOrigin,
    pub employer: String,
}

/// Where a period of the tenure comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TenureOrigin {
    /// The tenure table of the person card.
    Card,
    /// An employment in the database.
    Employment,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "HrTenure")]
pub struct Tenure {
    pub insurance: Ymd,
    pub general: Ymd,
    pub ours: Ymd,
    pub sick_percent: i64,
    pub periods: Vec<TenurePeriod>,
}

/// Union length of periods: calendar years and months of the merged periods summed.
fn union_ymd(mut periods: Vec<(NaiveDate, NaiveDate)>, on: NaiveDate) -> Ymd {
    periods.retain(|(f, _)| *f <= on);
    for p in periods.iter_mut() {
        p.1 = p.1.min(on);
    }
    periods.sort();
    let mut merged: Vec<(NaiveDate, NaiveDate)> = Vec::new();
    for (f, t) in periods {
        if let Some(last) = merged.last_mut()
            && f <= dates::next_day(last.1)
        {
            last.1 = last.1.max(t);
            continue;
        }
        merged.push((f, t));
    }
    let (mut y, mut m, mut d) = (0i64, 0i64, 0i64);
    for (f, t) in merged {
        let (a, b, c) = span(f, t);
        y += a;
        m += b;
        d += c;
    }
    m += d / 30;
    d %= 30;
    y += m / 12;
    m %= 12;
    Ymd {
        years: y,
        months: m,
        days: d,
    }
}

/// ч. 1 ст. 17 Закону № 1105-XIV (before 2023, ч. 1 ст. 24): the percentage that the insurance
/// tenure `t` reaches in the bands of the norm `payroll.sick_pay_scale` in force on `on`. «від N»
/// includes N, while the last band, «понад вісім років», starts strictly above its bound (exactly 3
/// → 60 %, 5 → 70 %, 8 → 70 %).
pub fn sick_percent(ctx: &dyn PostingReads, t: &Ymd, on: NaiveDate) -> Result<i64> {
    use rust_decimal::prelude::ToPrimitive;
    // Before 01.01.2015 the scale was 60 / 80 / 100 % with another average: not computed.
    let (scale, mut bands) = crate::payroll::sick_pay_bands_on(ctx, on)?;
    bands.sort_by_key(|b| b.tenure_from_years);
    let top = bands.last().map(|b| b.tenure_from_years);
    let reaches = |from: u32| {
        let from = i64::from(from);
        if Some(from) == top.map(i64::from) && from > 0 {
            t.years > from || (t.years == from && (t.months > 0 || t.days > 0))
        } else {
            t.at_least_years(from)
        }
    };
    let band = bands
        .iter()
        .rev()
        .find(|b| reaches(b.tenure_from_years))
        .ok_or_else(|| {
            Error::business(format!(
                "Норма «{}» на {} не має смуги для страхового стажу {} р.",
                scale,
                format_date_ua(on),
                t.years
            ))
        })?;
    band.percent.value().to_i64().ok_or_else(|| {
        Error::internal(format!(
            "норма «{}»: відсоток {}",
            scale,
            band.percent.value()
        ))
    })
}

/// A person's tenure on a date (`hr.tenure.get`). `person` is a person card: the use case checks
/// it, and the personal file passes the employee's person.
pub fn tenure(
    ctx: &ReadCtx<'_>,
    person: Ref<Person>,
    on: NaiveDate,
    org: Option<&Id>,
) -> Result<Tenure> {
    tenure_of(ctx, &Employments::load(ctx, org)?, person, on)
}

/// The labour employments of the base by the person, for the tenure of many people in one read of
/// the cards.
pub(crate) struct Employments(BTreeMap<Id, Vec<(Id, Employee)>>);

impl Employments {
    /// Of the organization, or of every organization of the base.
    pub(crate) fn load(ctx: &ReadCtx<'_>, org: Option<&Id>) -> Result<Employments> {
        let orgs: Vec<Id> = match org {
            Some(o) => vec![*o],
            None => ctx
                .catalog_items(Organization::CODE, None)?
                .into_iter()
                .map(|o| o.id)
                .collect(),
        };
        let mut out: BTreeMap<Id, Vec<(Id, Employee)>> = BTreeMap::new();
        for o in orgs {
            for e in ctx.catalog_items(EMPLOYEE, Some(&o))? {
                // Every record has its person.
                let emp = Employee::from_item(&e)?;
                if !emp.employment.is_contractor() {
                    out.entry(emp.person.id()).or_default().push((o, emp));
                }
            }
        }
        Ok(Employments(out))
    }
}

fn tenure_of(
    ctx: &ReadCtx<'_>,
    employments: &Employments,
    person: Ref<Person>,
    on: NaiveDate,
) -> Result<Tenure> {
    let card = ctx.catalog_item_of(module_sdk_ledger::people::PERSON, &person.id())?;
    let mut periods = Vec::new();
    let mut insurance = Vec::new();
    let mut general = Vec::new();
    let row = TenureRow::F;
    for r in table_rows(&card.data, TENURE) {
        let (Some(f), Some(t)) = (r.read(row.from)?, r.read(row.to)?) else {
            continue;
        };
        // A blank flag counts as set (the default of the row).
        if r.read(row.insurance)?.is_none_or(|b| b) {
            insurance.push((f, t));
        }
        if r.read(row.general)?.is_none_or(|b| b) {
            general.push((f, t));
        }
        periods.push(TenurePeriod {
            from: f,
            to: t,
            origin: TenureOrigin::Card,
            employer: r.read_or_default(row.employer)?,
        });
    }
    let mut ours = Vec::new();
    for (o, emp) in employments.0.get(&person.id()).into_iter().flatten() {
        let tl = Timeline::load(ctx, o, emp)?;
        for s in &tl.segments {
            // saturate: an employment without an end lasts to the date of the card
            let t = s.to.unwrap_or(on);
            ours.push((s.from, t));
            insurance.push((s.from, t));
            general.push((s.from, t));
        }
        for (f, t) in merge(
            tl.segments
                .iter()
                // saturate: an employment without an end lasts to the date of the card
                .map(|s| (s.from, s.to.unwrap_or(on)))
                .collect(),
        ) {
            periods.push(TenurePeriod {
                from: f,
                to: t,
                origin: TenureOrigin::Employment,
                employer: ctx.repr(&o.to_string())?,
            });
        }
    }
    let ins = union_ymd(insurance, on);
    Ok(Tenure {
        sick_percent: sick_percent(ctx, &ins, on)?,
        insurance: ins,
        general: union_ymd(general, on),
        ours: union_ymd(ours, on),
        periods,
    })
}

/// The percent of the sick pay the tenure the base knows gives for an incapacity that begins on
/// `start` (ч. 1 ст. 17 Закону № 1105-XIV): the tenure on the day before it. `None` — the tenure is
/// not known: the person card has no insurance periods before the employment, and the employment
/// alone does not reach the full pay. The employment is then only a part of the tenure, and the
/// lower percent it gives has no ground.
pub(crate) fn offered_sick_percent(
    ctx: &ReadCtx<'_>,
    emp: &Employee,
    start: NaiveDate,
) -> Result<Option<i64>> {
    // The employments in every organization of the base are insurance tenure.
    let employments = Employments::load(ctx, None)?;
    let known = known_tenure(ctx, &employments, emp, dates::prev_day(start))?;
    Ok(known.map(|t| t.sick_percent))
}

/// The tenure on the end of `on` the percent of the sick pay may rest on: the periods entered in
/// the person card, or the employment in the base alone when it already gives the full pay. `None`:
/// not known ([`offered_sick_percent`]).
pub(crate) fn known_tenure(
    ctx: &ReadCtx<'_>,
    employments: &Employments,
    emp: &Employee,
    on: NaiveDate,
) -> Result<Option<Tenure>> {
    let known = tenure_of(ctx, employments, emp.person, on)?;
    let entered = known.insurance != known.ours;
    Ok((entered || known.sick_percent == FULL_PERCENT).then_some(known))
}

/// The full pay: a longer tenure gives no more.
pub(crate) const FULL_PERCENT: i64 = 100;

fn merge(mut v: Vec<(NaiveDate, NaiveDate)>) -> Vec<(NaiveDate, NaiveDate)> {
    v.sort();
    let mut out: Vec<(NaiveDate, NaiveDate)> = Vec::new();
    for (f, t) in v {
        if let Some(l) = out.last_mut()
            && f <= dates::next_day(l.1)
        {
            l.1 = l.1.max(t);
            continue;
        }
        out.push((f, t));
    }
    out
}

/// The label of a code of `E`; empty for an unknown code.
fn code_label<E: FieldEnum>(code: &str) -> String {
    E::parse(code).map(|k| k.label()).or_blank()
}

/// A date the program wrote in the JSON of a card or a record; `None` if blank. A text that is no
/// date is an error that names the field `what`, never a blank one.
pub(crate) fn json_date(v: &Value, what: &str) -> Result<Option<NaiveDate>> {
    match v.as_str().map(str::trim).filter(|text| !text.is_empty()) {
        Some(text) => parse_date(text)
            .map(Some)
            .map_err(|_| Error::internal(format!("некоректна дата «{text}» ({what})"))),
        None => Ok(None),
    }
}

/// The aggregate behind the screen «Особова справа» and the form П-2.
pub fn personal_card(
    ctx: &ReadCtx<'_>,
    org: &Id,
    emp: &Employee,
    date: NaiveDate,
) -> Result<PersonalCard> {
    let item = ctx.catalog_item_of(EMPLOYEE, &emp.id)?;
    let tl = Timeline::load(ctx, org, emp)?;
    let person = emp.person_card(ctx)?;
    let terms = card_terms(ctx, emp, &tl, date)?;
    let stated = StatedTerms {
        records: ctx.info_history(HR_REGISTER, Some(org), &[&emp.id.to_string()])?,
        item: &item,
        date,
    };
    let rec = HrTermsRecord::F;
    let contract_end = stated.latest(rec.contract_end.name());
    let absences = Absences::load(ctx, org, None)?;
    let probation_end = probation_on(ctx, &stated, &absences, emp, &tl)?;
    let history = events::events(
        ctx,
        org,
        NaiveDate::MIN,
        NaiveDate::MAX,
        Some(emp.reference()),
        &[],
    )?;
    let vacations = vacation_rights::employee_rights(ctx, org, emp, &tl, date)?;
    Ok(PersonalCard {
        deadlines: deadlines(&contract_end, &probation_end)?,
        employee: card_employee(emp, &tl, &stated, contract_end, probation_end),
        terms,
        history,
        vacations,
        absences: year_absences(&absences, emp, date),
        military: person::military_on(&person, date)?.map(Value::Object),
        tenure: tenure(ctx, emp.person, date, None)?,
        person: person_json(ctx, &person)?,
    })
}

/// The employment terms on the date (or the last ones); a term they do not set is that of the card.
fn card_terms(
    ctx: &ReadCtx<'_>,
    emp: &Employee,
    tl: &Timeline,
    date: NaiveDate,
) -> Result<Option<CardTerms>> {
    let terms = tl
        .terms_on(date)
        .map(OnDate::into_value)
        .or_else(|| tl.last_terms(date).map(OnDate::into_value));
    let Some(t) = terms else {
        return Ok(None);
    };
    let name = |id: Option<Id>| id.map(|id| ctx.repr(&id.to_string())).transpose();
    let division = t.division.or(emp.division);
    let position = t.position.or(emp.position);
    Ok(Some(CardTerms {
        division,
        division_name: name(division)?,
        position,
        position_name: name(position)?,
        salary: t.salary,
        rate: t.rate.value().normalize().to_string(),
        schedule: t.schedule.or(emp.work_schedule),
    }))
}

/// What the personnel orders up to the date and the card state.
struct StatedTerms<'a> {
    records: Vec<InfoRecord>,
    item: &'a CatalogItem,
    date: NaiveDate,
}

impl StatedTerms<'_> {
    /// The value of the last record that has the field, else of the card; null if neither does.
    fn latest(&self, field: &str) -> Value {
        self.records
            .iter()
            .rev()
            .filter(|r| r.period <= self.date)
            .find_map(|r| {
                r.value
                    .get(field)
                    .filter(|v| !v.is_null() && v.as_str() != Some(""))
            })
            .or_else(|| self.item.data.get(field))
            // saturate: a term that nobody stated is null in the card, by the contract of the
            // method
            .map_or(Value::Null, Value::clone)
    }
}

/// The end of the probation as the order states it, moved by the days the employee did not work: ч.
/// 3 ст. 27 КЗпП does not count them toward the term (`crate::hr::queries::probation`).
fn probation_on(
    ctx: &ReadCtx<'_>,
    stated: &StatedTerms<'_>,
    absences: &Absences,
    emp: &Employee,
    tl: &Timeline,
) -> Result<Value> {
    let ordered = stated.latest(HrTermsRecord::F.probation_end.name());
    let Some(order_end) = json_date(&ordered, "Випробування до")? else {
        return Ok(ordered);
    };
    let start = tl.employment_start(stated.date);
    let (end, _) = probation_end(ctx, absences, &emp.id, start, order_end)?;
    Ok(json!(end))
}

/// The absences of the year of the date; an open one is shown to the end of the year.
fn year_absences(absences: &Absences, emp: &Employee, date: NaiveDate) -> Vec<CardAbsence> {
    let year_start = dates::first_day_of_year(date);
    let year_end = dates::last_day_of_year(date);
    absences
        .of(&emp.id)
        .filter(|a| a.to >= year_start && a.from <= year_end)
        .map(|a| CardAbsence {
            doc: a.doc,
            number: a.number.clone(),
            kind: if a.open_end {
                format!("{} (без дати закінчення)", a.kind.label())
            } else {
                a.kind.label().to_string()
            },
            from: a.from,
            to: a.to.min(year_end),
        })
        .collect()
}

fn deadlines(contract_end: &Value, probation_end: &Value) -> Result<Vec<CardDeadline>> {
    let mut out = Vec::new();
    for (kind, date, label) in [
        ("contract", contract_end, "Строк трудового договору"),
        ("probation", probation_end, "Випробування"),
    ] {
        if let Some(date) = json_date(date, label)? {
            out.push(CardDeadline {
                kind: kind.to_string(),
                date,
                label: format!("{label} до {}", fmt_date(date)),
            });
        }
    }
    Ok(out)
}

fn card_employee(
    emp: &Employee,
    tl: &Timeline,
    stated: &StatedTerms<'_>,
    contract_end: Value,
    probation_end: Value,
) -> CardEmployee {
    let contract_kind = stated.latest(HrTermsRecord::F.contract_kind.name());
    // A blank kind means «Безстроковий» (the default of the order); an unknown code has no label.
    let contract_kind_name = match contract_kind.as_str() {
        Some(code) => code_label::<ContractKind>(code),
        None => ContractKind::Indefinite.label().to_string(),
    };
    CardEmployee {
        id: emp.id,
        name: emp.name.clone(),
        tab_number: emp.code.clone(),
        rnokpp: emp.rnokpp.clone(),
        employment: emp.employment.code().to_string(),
        employment_name: FieldEnum::label(emp.employment).to_string(),
        hire_date: tl.employment_start(stated.date),
        dismissal_date: tl.employment_end(stated.date),
        contract_kind,
        contract_kind_name,
        contract_end,
        probation_end,
        person: emp.person.id(),
    }
}

/// The card of the natural person with its name and the names of the references in the rows of its
/// tables (`tck$` of the military records), so that the client never lists a catalog to name an id.
fn person_json(ctx: &ReadCtx<'_>, person: &CatalogItem) -> Result<Value> {
    let mut data = person.data.clone();
    if let Some(meta) = ctx.app().catalog_meta(&person.catalog_type) {
        for table in &meta.tables {
            let Some(Value::Array(rows)) = data.get_mut(&table.name) else {
                continue;
            };
            for row in rows.iter_mut().filter_map(Value::as_object_mut) {
                ctx.enrich_row(&table.fields, row)?;
            }
        }
    }
    data.insert("name".into(), json!(person.name));
    Ok(Value::Object(data))
}

/// Lines `(section, field, value)` of the card for the report `hr.personal_card`.
pub fn lines(card: &Value) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let s = |v: &Value| match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other @ (Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_)) => {
            other.to_string()
        }
    };

    // A date as people read it: «14.03.1972».
    let day = |v: &Value| {
        let text = s(v);
        // saturate: not a date (an empty value): the text as it is
        parse_date(&text).map_or(text, format_date_ua)
    };
    let e = &card["employee"];
    let p = &card["person"];
    let mut push = |sec: &str, f: &str, v: String| out.push((sec.to_string(), f.to_string(), v));
    push(
        "I. Загальні відомості",
        "Прізвище, ім'я, по батькові",
        s(&e["name"]),
    );
    push(
        "I. Загальні відомості",
        "Табельний номер",
        s(&e["tabNumber"]),
    );
    push("I. Загальні відомості", "РНОКПП", s(&e["rnokpp"]));
    push(
        "I. Загальні відомості",
        "Дата народження",
        day(&p["birthDate"]),
    );
    push(
        "I. Загальні відомості",
        "Місце народження",
        s(&p["birthPlace"]),
    );
    push("I. Загальні відомості", "Вид роботи", s(&e["employment$"]));
    push(
        "I. Загальні відомості",
        "Трудовий договір",
        s(&e["contractKind$"]),
    );
    for ed in p["education"].as_array().into_iter().flatten() {
        push(
            "I. Загальні відомості",
            "Освіта",
            format!(
                "{} {} {}",
                code_label::<person::EducationLevel>(&s(&ed["level"])),
                s(&ed["institution"]),
                s(&ed["year"])
            )
            .trim()
            .to_string(),
        );
    }
    if let Some(m) = card["military"].as_object() {
        let get = |k: &str| m.get(k).map(s).or_blank();
        push(
            "II. Відомості про військовий облік",
            "Категорія обліку",
            code_label::<person::MilitaryCategory>(&get("category")),
        );
        push(
            "II. Відомості про військовий облік",
            "Військове звання",
            get("rank"),
        );
        push("II. Відомості про військовий облік", "ВОС", get("vos"));
    }
    for h in card["history"].as_array().into_iter().flatten() {
        if h["event"] != "ABSENCE" {
            push(
                "IV. Призначення і переведення",
                &day(&h["effectiveDate"]),
                format!("{} ({})", s(&h["summary"]), s(&h["number"])),
            );
        }
    }
    for a in card["absences"].as_array().into_iter().flatten() {
        push(
            "V. Відпустки",
            &day(&a["from"]),
            format!(
                "{} {}–{} ({})",
                s(&a["kind"]),
                day(&a["from"]),
                day(&a["to"]),
                s(&a["number"])
            ),
        );
    }
    out
}
