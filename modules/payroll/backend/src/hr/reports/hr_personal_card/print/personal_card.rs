//! `hr.personal_card`: «Особова картка працівника», типова форма № П-2 (наказ Держкомстату та
//! Міністерства оборони України від 25.12.2009 № 495/656). The print target is the report
//! `hr.personal_card` with the parameters `{org, employee, date}` (there is no print target
//! «catalog item» yet); the data is [`crate::hr::queries::card::hr_personal_card`].
//!
//! Sections by the form of the order № 495/656 (checked):
//! * the head: the date of filling, personnel number, РНОКПП, sex, kind of work, the employment
//!   contract;
//! * I «Загальні відомості», пп. 1–12 of the form: name, birth, citizenship, education,
//!   post-graduate training (to be filled in by hand), last place of work, tenure (general; the
//!   tenure for the long-service allowance is filled in by hand), the date and reason of the last
//!   dismissal and the pension (by hand), marital status and family, addresses, passport;
//! * II «Відомості про військовий облік»: the row of the person's table `military` in force on the
//!   date (Порядок № 1487);
//! * III «Професійна освіта на виробництві (за рахунок підприємства-роботодавця)»: lines to fill in
//!   by hand;
//! * IV «Призначення і переведення»: the HR orders in the register `payroll.hr` with the terms from
//!   them;
//! * V «Відпустки»: the vacations in the year of the date and the unused days by kind;
//! * «Додаткові відомості» (a line of the form, not a section): the deadlines of the contract and
//!   the probation, the insurance record, the foreign languages;
//! * «Дата і причина звільнення (підстава)».

use chrono::NaiveDate;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::people::person::{Citizenship, Sex};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::{
    data,
    data::{Align, Col, Table},
};
use module_sdk_ledger::typed::TypedRow;
use serde::Serialize;

use crate::domain::text::OrBlank;
use crate::hr::documents::dismissal::DismissalHeader;
use crate::hr::documents::vacation::VacationHeader;
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::catalogs::person::{
    EDUCATION_LEVELS, FITNESS, MARITAL, MILITARY_CATEGORIES, STAFF_KINDS,
};
use crate::hr::print::common::{data_value, enum_label, hr_officer, item_name};
use crate::hr::queries::card::{PersonalCard, Ymd, json_date};
use crate::hr::queries::employment::{AbsenceKind, Absences, Timeline};
use crate::hr::queries::events::{HrEvent, HrEventKind};
use crate::hr::queries::vacation_rights::Rights;
use crate::hr::reports::common::read_params;
use crate::hr::reports::hr_personal_card::PersonalCardParams;
use crate::print::common::{hryvnias, org_block, position_text, source, terms_on};

pub const PERSONAL_CARD: &str = "hr.personal_card";
pub const PERSONAL_CARD_REPORT: &str = "hr.personal_card";

const TEMPLATE: &str = include_str!("../../../../../templates/personal_card.typ");

/// Reference of the standard form П-2 (наказ Держкомстату та Міноборони від 25.12.2009
/// № 495/656).
pub fn form_ref_p2() -> Value {
    json!([
        "Типова форма № П-2",
        "ЗАТВЕРДЖЕНО",
        "наказом Держкомстату та Міністерства",
        "оборони України",
        "від 25.12.2009 № 495/656",
    ])
}

fn s(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "так" } else { "ні" }.to_string(),
        other @ (Value::Number(_) | Value::Array(_) | Value::Object(_)) => other.to_string(),
    }
}

/// `ДД.ММ.РРРР` of an ISO date of the JSON (empty for none); `what` names the field in the error of
/// a text that is no date.
fn date_of(v: &Value, what: &str) -> Result<String> {
    Ok(json_date(v, what)?.or_blank())
}

/// «3 р. 2 міс. 1 дн.» of a stage (empty for none).
fn ymd_text(v: &Ymd) -> String {
    format!("{} р. {} міс. {} дн.", v.years, v.months, v.days)
}

/// Section I of the data of `personal_card.typ`.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct GeneralData {
    name: String,
    birth_date: String,
    birth_place: String,
    citizenship: String,
    education: Value,
    last_job: String,
    stage_general: String,
    marital: String,
    family: Value,
    address_actual: String,
    address_registered: String,
    phone: String,
    passport: String,
}

/// «Дата і причина звільнення (підстава)».
#[derive(Serialize, Debug, Clone, PartialEq)]
struct DismissalData {
    date: String,
    reason: String,
    order: String,
}

/// The data of the template `personal_card.typ`.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct PersonalCardData {
    frame: Value,
    form_ref: Value,
    org: Value,
    subtitle: &'static str,
    /// The «label — value» lines in the form's head.
    head: Vec<[String; 2]>,
    contract: Vec<[String; 2]>,
    general: GeneralData,
    military: Value,
    history: Value,
    vacations: Value,
    balances: Value,
    extra: Vec<String>,
    dismissal: Option<DismissalData>,
    signatures: Vec<Value>,
}

fn rows_of(v: &Value) -> Vec<&Value> {
    v.as_array().into_iter().flatten().collect()
}

/// Pads a table with `n` blank lines, to be filled in by hand when there is no data.
fn pad_blank(t: &mut Table, rows: usize, cols: usize) {
    for _ in 0..rows {
        t.row(vec![String::new(); cols]);
    }
}

/// Section I; the person card (`person`) is read by its keys.
fn general(card: &PersonalCard) -> Result<GeneralData> {
    let p = &card.person;
    let citizenship = match Citizenship::parse(&s(&p["citizenship"])) {
        Some(Citizenship::Ukraine) => "громадянин(ка) України",
        Some(Citizenship::Foreign) => "іноземець (особа без громадянства)",
        None => "",
    };
    let registered = match s(&p["addressRegistered"]) {
        // An object of the parts or an old line (C1: the address is a composite field).
        r if r.is_empty() => p
            .as_object()
            .map(|d| module_sdk_ledger::core_catalogs::address_text(d, "address"))
            .or_blank(),
        r => r,
    };
    let actual = s(&p["addressActual"]);
    Ok(GeneralData {
        name: card.employee.name.clone(),
        birth_date: date_of(&p["birthDate"], "Дата народження")?,
        birth_place: s(&p["birthPlace"]),
        citizenship: citizenship.to_string(),
        education: education(p),
        last_job: last_job(p),
        stage_general: ymd_text(&card.tenure.general),
        marital: enum_label(MARITAL, &s(&p["maritalStatus"])),
        family: family(p),
        address_actual: if actual.is_empty() {
            registered.clone()
        } else {
            actual
        },
        address_registered: registered,
        phone: s(&p["phone"]),
        passport: passport(p)?,
    })
}

/// The parts that are filled in, separated by a comma.
fn listed(parts: [String; 2]) -> String {
    parts
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn education(person: &Value) -> Value {
    let mut t = Table::new(vec![
        Col::text("Рівень освіти", 2),
        Col::text("Назва освітнього закладу", 3),
        Col::text("Диплом (свідоцтво), серія, номер", 2),
        Col::fixed("Рік закінчення", 16, Align::Center),
        Col::text("Спеціальність (професія), кваліфікація за дипломом", 3),
    ])
    .size(75);
    let rows = rows_of(&person["education"]);
    for r in &rows {
        t.row(vec![
            enum_label(EDUCATION_LEVELS, &s(&r["level"])),
            s(&r["institution"]),
            s(&r["diploma"]),
            s(&r["year"]),
            listed([s(&r["specialty"]), s(&r["qualification"])]),
        ]);
    }
    if rows.is_empty() {
        pad_blank(&mut t, 1, 5);
    }
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    t.to_json()
}

fn family(person: &Value) -> Value {
    let mut t = Table::new(vec![
        Col::text("Ступінь родинного зв'язку", 2),
        Col::text("Прізвище, ім'я, по батькові", 4),
        Col::fixed("Рік народження", 22, Align::Center),
    ])
    .size(75);
    let rows = rows_of(&person["family"]);
    for r in &rows {
        t.row(vec![s(&r["relation"]), s(&r["name"]), s(&r["birthYear"])]);
    }
    if rows.is_empty() {
        pad_blank(&mut t, 2, 3);
    }
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    t.to_json()
}

/// The last place of work before this employer: the latest row of the table `tenure` of the person.
fn last_job(person: &Value) -> String {
    rows_of(&person["tenure"])
        .into_iter()
        .max_by_key(|r| s(&r["to"]))
        .map(|r| listed([s(&r["employer"]), s(&r["position"])]))
        .or_blank()
}

/// The number of the passport with the body and the date of the issue; empty without the number.
fn passport(person: &Value) -> Result<String> {
    let mut text = s(&person["passport"]);
    let by = s(&person["passportIssuedBy"]);
    let issued = date_of(&person["passportIssueDate"], "Дата видачі паспорта")?;
    if text.is_empty() {
        return Ok(text);
    }
    if !by.is_empty() {
        text.push_str(&format!(", виданий {by}"));
    }
    if !issued.is_empty() {
        text.push_str(&format!(" {issued}"));
    }
    Ok(text)
}

/// Section II: the military registration on the date.
fn military(ctx: &ReadCtx<'_>, card: &PersonalCard) -> Result<Value> {
    // The row of the table «Військовий облік» of the person card is read by its keys.
    let Some(m) = card.military.as_ref().filter(|m| !m.is_null()) else {
        return Ok(Value::Null);
    };
    let tck = module_sdk_ledger::stored_id(
        m["tck"].as_str(),
        "поле «ТЦК та СП» військового обліку картки",
    )?;
    let tck = match tck {
        Some(id) => item_name(ctx, Some(id))?,
        None => String::new(),
    };
    let vod = [
        s(&m["vodNumber"]),
        date_of(&m["vodDate"], "Дата військово-облікового документа")?,
    ]
    .into_iter()
    .filter(|x| !x.is_empty())
    .collect::<Vec<_>>()
    .join(" від ");
    Ok(json!([
        [
            "Категорія обліку",
            enum_label(MILITARY_CATEGORIES, &s(&m["category"]))
        ],
        ["Склад", enum_label(STAFF_KINDS, &s(&m["staffKind"]))],
        ["Військове звання", s(&m["rank"])],
        ["Військово-облікова спеціальність (ВОС) №", s(&m["vos"])],
        [
            "Придатність до військової служби",
            enum_label(FITNESS, &s(&m["fitness"]))
        ],
        ["Номер облікового запису в Реєстрі", s(&m["registryNumber"])],
        ["Військово-обліковий документ", vod],
        ["ТЦК та СП, у якому перебуває на обліку", tck],
        [
            "Перебування на спеціальному обліку",
            if m["specialRecord"] == true {
                "так"
            } else {
                "ні"
            }
        ],
        ["Відстрочка до", date_of(&m["deferralTo"], "Відстрочка до")?],
    ]))
}

/// Section IV: the HR orders (hire, transfers, salary changes) with the terms they set.
fn appointments(
    ctx: &ReadCtx<'_>,
    history: &[HrEvent],
    tl: &Timeline,
    emp: &Employee,
) -> Result<(Value, Option<DismissalData>)> {
    let mut t = Table::new(vec![
        Col::fixed("Дата", 18, Align::Center),
        Col::text("Назва структурного підрозділу", 3),
        Col::text("Професія, посада", 3),
        Col::fixed("Код за КП", 15, Align::Center),
        Col::fixed("Розряд (оклад), грн", 22, Align::Right),
        Col::text("Підстава, наказ №", 3),
        Col::fixed("Підпис працівника", 20, Align::Center),
    ])
    .size(75)
    .numbers();
    let mut dismissal = None;
    let mut n = 0;
    for e in history {
        let order = format!("наказ № {} від {}", e.number, format::date(e.date));
        if e.event == Some(HrEventKind::Absence) {
            continue;
        }
        if e.event == Some(HrEventKind::Dismissal) {
            dismissal = Some(DismissalData {
                // The event is on the day after the last working day.
                date: format::date(dates::prev_day(e.effective_date)),
                reason: dismissal_reason(&ctx.document(&e.doc)?)?,
                order,
            });
            continue;
        }
        n += 1;
        let terms = terms_on(tl, emp, e.effective_date);
        let (position, code) = position_text(ctx, terms.position.or(emp.position))?;
        let division = item_name(ctx, terms.division.or(emp.division))?;
        // The kind of the order (the first part of the summary), the changes are the columns.
        let kind = e.summary.split(';').next().or_blank();
        t.row(vec![
            format::date(e.effective_date),
            division,
            position,
            code,
            format::amount(terms.salary),
            format!("{} ({order})", kind.trim()),
            String::new(),
        ]);
    }
    if n == 0 {
        pad_blank(&mut t, 2, 7);
    }
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok((t.to_json(), dismissal))
}

/// The ground of a dismissal: the wording of the law, or the free text of the order.
fn dismissal_reason(order: &Document) -> Result<String> {
    let f = DismissalHeader::F;
    let ground = order
        .header
        .read(f.basis_code)?
        .and_then(crate::payroll::termination_text);
    match ground {
        Some(text) => Ok(text.to_string()),
        None => order.header.read_or_default(f.reason),
    }
}

/// Section V: the vacations of the year of the date and the unused days by kind.
fn vacations(
    ctx: &ReadCtx<'_>,
    org: &Id,
    emp: &Employee,
    rights: &Rights,
    date: NaiveDate,
) -> Result<(Value, Value)> {
    let mut t = Table::new(vec![
        Col::text("Вид відпустки", 4),
        Col::text("За який період", 3),
        Col::fixed("Дата початку відпустки", 22, Align::Center),
        Col::fixed("Дата закінчення відпустки", 22, Align::Center),
        Col::text("Підстава, наказ №", 2),
    ])
    .size(75)
    .numbers();
    let from = dates::first_day_of_year(date);
    let to = dates::last_day_of_year(date);
    let mut list: Vec<_> = Absences::load(ctx, org, None)?
        .of(&emp.id)
        .filter(|a| a.to >= from && a.from <= to)
        .filter(|a| {
            matches!(
                a.kind,
                AbsenceKind::PaidVacation
                    | AbsenceKind::UnpaidVacation
                    | AbsenceKind::UnpaidMandatory
                    | AbsenceKind::ChildCare
                    | AbsenceKind::Maternity
            )
        })
        .cloned()
        .collect();
    list.sort_by_key(|a| a.from);
    for a in &list {
        let d = ctx.document(&a.doc)?;
        let f = VacationHeader::F;
        // A blank kind means the kind of the absence; a kind that the form does not offer gets no
        // label (only the offered codes have labels); a damaged one is an error of the field.
        let label = match d.header.read(f.vacation_kind)? {
            None => a.kind.label().to_string(),
            Some(k) => enum_label(crate::hr::documents::vacation::VACATION_KINDS, k.code()),
        };
        let period = match (
            d.header.read(f.work_year_from)?,
            d.header.read(f.work_year_to)?,
        ) {
            (Some(f), Some(t)) => format!("з {} по {}", format::date(f), format::date(t)),
            _ => String::new(),
        };
        t.row(vec![
            label,
            period,
            format::date(a.from),
            format::date(a.to),
            format!("наказ № {} від {}", d.number, format::date(d.date)),
        ]);
    }
    if list.is_empty() {
        pad_blank(&mut t, 2, 5);
    }
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    let balances = rights
        .totals
        .iter()
        .map(|k| {
            json!([
                k.kind_label,
                format!("{} к. дн.", format::decimal(k.balance.decimal(), 0, 2))
            ])
        })
        .collect();
    Ok((t.to_json(), Value::Array(balances)))
}

/// «Особова картка працівника (П-2)».
pub struct PersonalCardForm;

impl PrintForm for PersonalCardForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(PERSONAL_CARD, "Особова картка працівника (П-2)")
            .report(PERSONAL_CARD_REPORT)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Report { params, .. } = input else {
            return Err(Error::internal(
                "«Особова картка працівника» друкується зі звіту «Особова картка працівника (П-2)»",
            ));
        };
        let p: PersonalCardParams = read_params(params)?;
        let (org_id, date) = (p.org.id(), p.date);
        let emp = Employee::load(ctx, &p.employee.id())?;
        let org = ctx.organization(&org_id, date)?;
        let card = crate::hr::queries::card::personal_card(ctx, &org_id, &emp, date)?;
        let tl = Timeline::load(ctx, &org_id, &emp)?;
        let e = &card.employee;
        let (history, dismissal) = appointments(ctx, &card.history, &tl, &emp)?;
        let (vacation_rows, balances) = vacations(ctx, &org_id, &emp, &card.vacations, date)?;
        let mut extra: Vec<String> = card.deadlines.iter().map(|d| d.label.clone()).collect();

        // The insurance record and the languages are not points of розділ I of the form.
        extra.push(format!(
            "Страховий стаж: {}",
            ymd_text(&card.tenure.insurance)
        ));
        let languages = s(&card.person["languages"]);
        if !languages.is_empty() {
            extra.push(format!("Знання іноземних мов: {languages}"));
        }
        if let Some(t) = tl.terms_on(date).map(OnDate::into_value) {
            extra.push(format!(
                "Умови праці на {}: оклад {}, ставка {}",
                format::date(date),
                hryvnias(t.salary),
                crate::print::common::rate_text(t.rate.value())
            ));
        }
        let title = "Особова картка працівника";
        let sex = match Sex::parse(&s(&card.person["sex"])) {
            Some(Sex::Male) => "чоловіча",
            Some(Sex::Female) => "жіноча",
            // print: a value that was not entered leaves a blank cell of the form
            None => "",
        };
        let line = |label: &str, value: String| [label.to_string(), value];
        let data = PersonalCardData {
            frame: data::report_frame(
                title,
                &format!("{}, на {}", emp.name, format::date(date)),
                false,
            ),
            form_ref: form_ref_p2(),
            org: org_block(&org),
            subtitle: "",
            head: vec![
                line("Дата заповнення", format::date(date)),
                line("Табельний номер", e.tab_number.clone()),
                line("РНОКПП", e.rnokpp.clone()),
                line("Стать", sex.to_string()),
                line("Вид роботи", e.employment_name.clone()),
            ],
            contract: vec![
                line("Трудовий договір", e.contract_kind_name.clone()),
                line(
                    "Дата укладення (прийняття на роботу)",
                    e.hire_date.map(format::date).or_blank(),
                ),
                line(
                    "Дата закінчення",
                    date_of(&e.contract_end, "Строк договору")?,
                ),
            ],
            general: general(&card)?,
            military: military(ctx, &card)?,
            history,
            vacations: vacation_rows,
            balances,
            extra,
            dismissal,
            signatures: vec![
                hr_officer(ctx, &org_id, date, "Працівник кадрової служби")?,
                data::signature("Працівник", "", &SignatoryName::of(&emp.name)),
            ],
        };
        let data = data_value(&data);
        let file = format!("{title} {} на {}", emp.name.trim(), format::date(date));
        Ok(source(TEMPLATE, data, file))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_helpers() {
        assert_eq!(date_of(&json!("2026-11-05"), "Дата").unwrap(), "05.11.2026");
        assert_eq!(date_of(&Value::Null, "Дата").unwrap(), "");
        let damaged = date_of(&json!("2026-13-05"), "Дата народження").unwrap_err();
        assert!(damaged.to_string().contains("Дата народження"), "{damaged}");
        assert_eq!(
            ymd_text(&Ymd {
                years: 3,
                months: 2,
                days: 1
            }),
            "3 р. 2 міс. 1 дн."
        );
        assert_eq!(form_ref_p2()[0], json!("Типова форма № П-2"));
    }
}
