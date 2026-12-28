//! The rows of annex Д1 ([`super::D1Row`]): one group of rows per employee and month of action from
//! the sums of the month ([`rows`]), a row without sums for the individuals without accruals
//! ([`days_only_rows`]), and the rows that change an earlier month ([`mark_pay_after_dismissal`],
//! [`turn_decreases`]).

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::kernel::{Exact, Percent, Rounding};
use module_sdk_ledger::prelude::*;

use super::staff::{ReportMonth, Staff, StaffRecord, employed_days};
use super::sums::{D1Key, EsvAcc, MonthSums, RecordMonth};
use super::{Cause, D1Row, allocate, diia_city};
use crate::hr::{AbsenceKind, Employee, PersonInfo, Timeline, WorkRate};
use crate::payroll::calc::dismissed_before;
use crate::payroll::model::rates::{EsvTariff, EsvTariffs, ReliefKind, esv_relief};
use crate::payroll::regforms::ktn13;

/// A row of Д1 with the cause of its change of an earlier month.
pub(super) struct Draft {
    pub row: D1Row,
    pub cause: Cause,
}

impl Draft {
    /// Whether the row is for a month before `p`.
    fn is_past(&self, p: Period) -> bool {
        self.row.action.is_some_and(|action| action < p)
    }
}

/// Whether the category is of a sickness (29, 36) or maternity (42, 43) benefit.
fn is_benefit(category: &str) -> bool {
    is_sick(category) || is_maternity(category)
}

fn is_sick(category: &str) -> bool {
    matches!(category, "29" | "36")
}

fn is_maternity(category: &str) -> bool {
    matches!(category, "42" | "43")
}

/// Whether the row holds the month's wages: category 1 or 2 without КТН.
fn is_wage(category: &str, ktn: &str) -> bool {
    matches!(category, "1" | "2") && ktn.is_empty()
}

/// The category of a row charged at a rate of ч. 13, 14 ст. 8 Закону № 2464-VI instead of the
/// general one `category` (Порядок № 4, додаток 1, «Таблиця відповідності кодів категорій»): the
/// table has a code of its own for every pair of the income and the rate. `None` — the code stays.
///
/// The wages of a person with a disability at 5,3 % have two codes: 30 for the societies УТОГ and
/// УТОС, 41 for the other all-Ukrainian organizations. The card of the organization knows only
/// «Підприємство УТОГ або УТОС», so the code is 30.
pub(super) fn relief_category(category: &str, tariff: EsvTariff) -> Option<&'static str> {
    match (tariff, category) {
        (EsvTariff::Society, "1") => Some("27"),
        (EsvTariff::Society, "2") => Some("30"),
        (EsvTariff::Society, "26") => Some("38"),
        (EsvTariff::Society, "29" | "36") => Some("37"),
        (EsvTariff::Society, "42" | "43") => Some("44"),
        (EsvTariff::Ngo, "2") => Some("28"),
        (EsvTariff::Ngo, "36") => Some("39"),
        (EsvTariff::Ngo, "43") => Some("45"),
        _ => None,
    }
}

/// Графа 08 of the wages: 2 for a person with a disability, otherwise 1.
pub(in crate::payroll::regforms) fn wage_category(disabled: bool) -> &'static str {
    if disabled { "2" } else { "1" }
}

/// The rows of the month: those with ESV by employee and month of action, then the rows without
/// sums.
pub(super) fn rows(
    month: ReportMonth<'_, '_>,
    sums: &MonthSums,
    staff: &mut Staff<'_, '_>,
) -> Result<Vec<Draft>> {
    let mut out = Vec::new();
    let relief = ReliefKind::of_org(&month.ctx.catalog_item(month.org)?)?;
    let mut tariffs: BTreeMap<Period, EsvTariffs> = BTreeMap::new();
    for (at, acc) in &sums.esv {
        // The row's tariff is told by the rate the document charged and the rates of ст. 8 Закону
        // № 2464-VI in force in its month of action (not by numbers of the law).
        let tariff = match tariffs.entry(at.action) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(slot) => {
                slot.insert(EsvTariffs::on(month.ctx, relief, at.action.first_day())?)
            }
        }
        .of_rate(acc.rate);
        let record = staff.load(&at.employee)?;
        let group = RowGroup {
            at: *at,
            acc,
            past: at.action < month.p,
            no_days_month: sums.no_days_months.contains(at),
            parts: accrual_parts(sums, at, record),
        };
        out.extend(group.rows(month, record, tariff));
    }

    let days_only = days_only_rows(month, &out)?;
    for row in &days_only {
        staff.load(&row.employee)?;
    }
    out.extend(days_only.into_iter().map(|row| Draft {
        row,
        cause: Cause::Other,
    }));
    Ok(out)
}

/// The accruals of one Д1 row.
pub(in crate::payroll::regforms) struct Part {
    pub key: D1Key,
    pub accrued: Amount,
    /// The Дія Сіті preferential part of `accrued`.
    pub pref: Amount,
}

/// The accruals of an employee in a month of action by Д1 row. A month with ESV and no accruals in
/// the report (the addition up to the minimum wage of a benefit accrued earlier) is a wage row
/// without accruals.
fn accrual_parts(sums: &MonthSums, at: &RecordMonth, record: &StaffRecord) -> Vec<Part> {
    let Some(accrued) = sums.d1.get(at) else {
        return vec![Part {
            key: D1Key {
                category: wage_category(record.disabled_in(at.action)).into(),
                ktn: String::new(),
                esv_row: "1.1".into(),
                cause: Cause::Other,
            },
            accrued: Amount::ZERO,
            pref: Amount::ZERO,
        }];
    };
    let preferential = sums.d1_pref.get(at);
    accrued
        .iter()
        .map(|(key, accrued)| Part {
            key: key.clone(),
            accrued: *accrued,
            pref: match preferential.and_then(|p| p.get(key)) {
                Some(pref) => *pref,
                None => Amount::ZERO,
            },
        })
        .collect()
}

/// Which row takes the change of the addition up to the minimum wage (графа 18) and how the base
/// and the ESV are split between the rows.
enum Addition {
    /// The Дія Сіті minimum contribution ([`diia_city::split`]).
    DiiaMinimum,
    /// A КТН 14 row with this sum. A storno of a past month's vacation pay (a negative КТН 10 row)
    /// keeps its own row, and the addition up to the minimum wage that the storno made necessary
    /// gets a row with КТН 14 (Порядок № 4, перелік КТН, код 14: «сума різниці між розміром
    /// мінімальної заробітної плати та фактично нарахованої заробітної плати … у зв'язку зі
    /// сторнуванням»). That row has only графи 18 and 20: the change of the effective base less the
    /// storno, never more than the month's addition.
    AfterStorno(Amount),
    /// A КТН 13 row next to this benefit row. A benefit accrued for a past month changes that
    /// month's difference up to the minimum wage ([`ktn13`]).
    NextToBenefit(usize),
    /// The month's wage row. That of the reporting month then gets a КТН 13 row of its own
    /// ([`ktn13::split_reporting_month`]).
    InWageRow,
}

/// The base within the maximum and the ESV of each row, and the row that takes the addition.
pub(in crate::payroll::regforms) struct Split {
    pub within: Vec<Amount>,
    pub esv: Vec<Amount>,
    pub main: usize,
}

/// The accruals and the ESV of an employee for one month of action.
struct RowGroup<'s> {
    at: RecordMonth,
    acc: &'s EsvAcc,
    /// The month of action is before the month of the report.
    past: bool,
    /// The month has a difference for lower-paid work ([`MonthSums::no_days_months`]).
    no_days_month: bool,
    parts: Vec<Part>,
}

impl RowGroup<'_> {
    fn rows(
        mut self,
        month: ReportMonth<'_, '_>,
        record: &StaffRecord,
        tariff: EsvTariff,
    ) -> Vec<Draft> {
        let diia = self.acc.diia && self.parts.iter().any(|p| p.pref.is_positive());
        let addition = self.addition(diia);
        let split = self.split(&addition);
        let main_add = match addition {
            Addition::AfterStorno(add) => add,
            Addition::DiiaMinimum | Addition::NextToBenefit(_) | Addition::InWageRow => {
                self.acc.min_change
            }
        };
        self.push_addition_row(&addition);

        let days_row = self.days_row();
        let action = self.at.action;
        let mut out = Vec::with_capacity(self.parts.len());
        for (i, part) in self.parts.into_iter().enumerate() {
            let D1Key {
                category,
                ktn,
                esv_row,
                cause,
            } = part.key;
            let mut row = D1Row::blank(record, action, category, self.acc.rate, tariff);
            // A КТН 13 row has no days: they are in the benefit row.
            if ktn != "13" {
                add_benefit_days(&mut row, month, action);
            }
            if days_row == Some(i) {
                add_employment_days(&mut row, month, record, action);
            }
            row.accrual_type = ktn;
            row.esv_row = esv_row;
            row.accrued = part.accrued;
            row.pref = part.pref;
            row.diia = diia && part.pref.is_positive();
            row.within_max = split.within[i];
            row.esv = split.esv[i];
            if i == split.main {
                row.min_add = main_add;
            }
            if row.accrual_type == "13" {
                ktn13::turn_decrease(&mut row, record.disabled_in(action));
            }
            out.push(Draft { row, cause });
        }
        out
    }

    fn accrued(&self) -> Vec<Amount> {
        self.parts.iter().map(|p| p.accrued).collect()
    }

    fn addition(&self, diia: bool) -> Addition {
        if diia {
            return Addition::DiiaMinimum;
        }
        if !self.past {
            return Addition::InWageRow;
        }
        if let Some(add) = self.addition_after_storno() {
            return Addition::AfterStorno(add);
        }
        match ktn13::benefit_row(&self.parts, self.acc.min_change) {
            Some(benefit) => Addition::NextToBenefit(benefit),
            None => Addition::InWageRow,
        }
    }

    /// The sum of the КТН 14 row; `None` without a storno of vacation pay.
    fn addition_after_storno(&self) -> Option<Amount> {
        let storno: Amount = self
            .parts
            .iter()
            .filter(|p| p.key.ktn == "10" && p.accrued.is_negative())
            .map(|p| p.accrued)
            .sum();
        if !storno.is_negative() || !self.acc.min_add.is_positive() {
            return None;
        }
        let accrued: Amount = self.parts.iter().map(|p| p.accrued).sum();
        let add = (self.acc.delta - accrued)
            .min_of(self.acc.min_add)
            .max_of(Amount::ZERO);
        add.is_positive().then_some(add)
    }

    fn split(&self, addition: &Addition) -> Split {
        let acc = self.acc;
        let accrued = self.accrued();
        match addition {
            Addition::DiiaMinimum => {
                let prefs: Vec<Amount> = self.parts.iter().map(|p| p.pref).collect();
                diia_city::split(acc, &accrued, &prefs)
            }
            Addition::AfterStorno(add) => {
                let own_esv = (Exact::from(*add) * acc.rate).round(Rounding::Kopeck);
                let mut esv = allocate(acc.esv - own_esv, &accrued);
                esv.push(own_esv);
                let mut within = accrued;
                within.push(Amount::ZERO);
                Split {
                    within,
                    esv,
                    main: self.parts.len(),
                }
            }
            Addition::NextToBenefit(_) => {
                ktn13::split(acc.delta, acc.min_change, acc.esv, acc.rate, &accrued)
            }
            Addition::InWageRow => {
                // A past month: the change of its addition, not the new one.
                let within = allocate(acc.delta - acc.min_change, &accrued);
                // saturate: without a wage row the addition goes to the first row of the month
                let main = self.wage_row().unwrap_or(0);
                let mut bases = within.clone();
                bases[main] += acc.min_change;
                let esv = allocate(acc.esv, &bases);
                Split { within, esv, main }
            }
        }
    }

    /// Adds the row that holds only the addition (графи 18 and 20).
    fn push_addition_row(&mut self, addition: &Addition) {
        let (beside, ktn) = match addition {
            Addition::AfterStorno(_) => (0, "14"),
            Addition::NextToBenefit(benefit) => (*benefit, "13"),
            Addition::DiiaMinimum | Addition::InWageRow => return,
        };
        let key = D1Key {
            ktn: ktn.into(),
            cause: Cause::Other,
            ..self.parts[beside].key.clone()
        };
        self.parts.push(Part {
            key,
            accrued: Amount::ZERO,
            pref: Amount::ZERO,
        });
    }

    fn wage_row(&self) -> Option<usize> {
        self.parts
            .iter()
            .position(|p| is_wage(&p.key.category, &p.key.ktn))
    }

    /// The row that states the days in labour relations. Порядок № 4, Д1: they are stated «лише в
    /// одному [рядку], а саме у тому, у якому зазначаються дані про суми заробітної плати (за їх
    /// наявності)», that is, in the month's wage row (no КТН). A month with only vacation pay states
    /// them in its first row (the month's vacation pay is a row of its own).
    fn days_row(&self) -> Option<usize> {
        self.wage_row().or_else(|| {
            self.parts
                .iter()
                .position(|p| !is_benefit(&p.key.category) && !self.days_stated_before(p))
        })
    }

    /// The storno of a past vacation, its КТН 14 row, a КТН 13 row and the difference for
    /// lower-paid work have no days: they were stated in the report of that month (for КТН 13, in
    /// the benefit row).
    fn days_stated_before(&self, part: &Part) -> bool {
        match part.key.ktn.as_str() {
            "13" | "14" => true,
            "10" => part.accrued.is_negative(),
            "1" => self.no_days_month,
            _ => false,
        }
    }
}

/// Графи 12 and 15: the days of the sickness or of the maternity leave in the month of a benefit
/// row.
fn add_benefit_days(row: &mut D1Row, month: ReportMonth<'_, '_>, action: Period) {
    let (from, to) = (action.first_day(), action.last_day());
    let days = |kind: AbsenceKind| {
        month
            .absences
            .days_of(&row.employee, from, to, |k| k == kind)
    };
    if is_sick(&row.category) {
        row.sick_days = days(AbsenceKind::Sick);
    } else if is_maternity(&row.category) {
        row.maternity_days = days(AbsenceKind::Maternity);
    }
}

/// Графи 13 and 14: the days of leave without pay and the days in labour relations.
fn add_employment_days(
    row: &mut D1Row,
    month: ReportMonth<'_, '_>,
    record: &StaffRecord,
    action: Period,
) {
    let (from, to) = (action.first_day(), action.last_day());
    row.unpaid_days = month
        .absences
        .days_of(&row.employee, from, to, AbsenceKind::is_unpaid_leave);
    row.employed_days = employed_days(&record.tl, action);
}

impl D1Row {
    /// A wage row of an employee for `action` with neither days nor sums.
    fn blank(
        record: &StaffRecord,
        action: Period,
        category: String,
        rate: Percent,
        tariff: EsvTariff,
    ) -> Self {
        let StaffRecord { emp, info, tl } = record;
        D1Row {
            employee: emp.id,
            rnokpp: info.insured_number(),
            last_name: info.last_name.clone(),
            first_name: info.first_name.clone(),
            middle_name: info.middle_name.clone(),
            citizen: info.citizen_ua,
            female: info.female_for_reports(),
            category,
            accrual_type: String::new(),
            action: Some(action),
            sick_days: 0,
            unpaid_days: 0,
            employed_days: 0,
            maternity_days: 0,
            accrued: Amount::ZERO,
            within_max: Amount::ZERO,
            min_add: Amount::ZERO,
            esv: Amount::ZERO,
            main: emp.employment.is_main_place(),
            part_time: part_time(emp, tl, action),
            nonfixed_hours: emp.nonfixed_hours(),
            rate,
            tariff,
            esv_row: "1.1".into(),
            pref: Amount::ZERO,
            diia: false,
            days_only: false,
        }
    }
}

/// Д1 rows without sums for the month of the report, for individuals in labour relations in the
/// month who have no Д1 row for it: a mobilized employee (ч. 3 ст. 119 КЗпП: the contract is not
/// terminated, the average earnings are not kept since 19.07.2022), a suspended contract (ст. 13
/// Закону № 2136-IX: «не тягне за собою припинення трудових відносин»), a leave without pay for the
/// whole month, or the month's vacation pay accrued in an earlier month. Порядок № 4 (наказ Мінфіну
/// від 13.01.2015 № 4, ред. № 39 і № 243), Д1, states the days in labour relations «лише в одному
/// [рядку], а саме у тому, у якому зазначаються дані про суми заробітної плати (за їх наявності)»,
/// so a row without sums exists. ЗІР 201.06 № 44669: «працівники стосовно яких у Додатку Д1 …
/// зазначено тільки кількість днів перебування у трудових відносинах, проте ним не здійснювалося
/// нарахування заробітної плати у звітному періоді» (зокрема відпустка без збереження на весь
/// період, лікарняний, оплачений у наступному періоді, відпускні, нараховані в попередньому
/// періоді). These rows are not counted in рядок 092 (J0500110: 103), which comes from the wages of
/// 4ДФ.
///
/// One row per natural person (the main record first): графа 08 is 1 (2 for a person with a
/// disability), no КТН, the month of action is that of the report, графа 13 holds the days of leave
/// without pay, графа 14 the calendar days in labour relations. No row is formed for civil-law and
/// gig contractors (no labour relations), or for a month spent entirely on maternity or child care
/// leave: the maternity benefit rows of the leave's months carry its days (графа 15), and the
/// practice for child care leave without income is not to show the person (unverified).
fn days_only_rows(month: ReportMonth<'_, '_>, rows: &[Draft]) -> Result<Vec<D1Row>> {
    let ReportMonth { ctx, org, p, .. } = month;
    let mut employees = Employee::list(ctx, org)?;
    // Individuals who have a row for the month; one of those rows holds their days in labour
    // relations.
    let mut covered: BTreeSet<String> = {
        let by_id: BTreeMap<Id, String> =
            employees.iter().map(|e| (e.id, e.person_key())).collect();
        rows.iter()
            .filter(|r| r.row.action == Some(p))
            .filter_map(|r| by_id.get(&r.row.employee).cloned())
            .collect()
    };
    employees.retain(|e| !e.employment.is_contractor());
    // Each person's main record comes first: it gets the person's row.
    employees.sort_by_key(|e| (!e.is_main(), e.id));

    // Only the rates of the ЄСВ: the row has no sums, so the maximum base, which is not known before
    // 2018, is not read.
    let relief = esv_relief(ctx, org, p)?.map(|r| r.kind);
    let rates = EsvTariffs::on(ctx, relief, p.first_day())?;
    let mut out = Vec::new();
    for emp in employees {
        let person = emp.person_key();
        if covered.contains(&person) {
            continue;
        }
        let tl = Timeline::load(ctx, org, &emp)?;
        let employed = employed_days(&tl, p);
        if employed == 0 {
            continue;
        }
        let maternity_or_care = month
            .absences
            .days_of(&emp.id, p.first_day(), p.last_day(), |k| {
                matches!(k, AbsenceKind::Maternity | AbsenceKind::ChildCare)
            });
        if maternity_or_care >= employed {
            continue;
        }
        covered.insert(person);

        let info = PersonInfo::of(ctx, &emp)?;
        let record = StaffRecord { emp, info, tl };
        let disabled = record.disabled_in(p);
        // The person's rate for the month (ч. 5, 13, 14 ст. 8 Закону № 2464-VI); the row has no
        // sums.
        let tariff = EsvTariff::of(relief, disabled);
        let rate = rates
            .rate(tariff)
            .ok_or_else(|| Error::internal("ставка єдиного внеску пільги не чинна в місяці"))?;
        let category = wage_category(disabled).to_string();
        let mut row = D1Row::blank(&record, p, category, rate, tariff);
        add_employment_days(&mut row, month, &record, p);
        row.days_only = true;
        out.push(row);
    }
    Ok(out)
}

/// Д1 графа 22 «неповний робочий час» (a provisional decision): set by the card's mark or by a rate
/// below 1 on any day of the month. Порядок № 4 (ред. № 243), Д1, sets the mark when the person
/// works «неповний робочий день … неповний робочий тиждень …» by the agreement of the parties
/// (ст. 56 КЗпП). A contract for half of the rate is such an agreement, and the Порядок ties the
/// mark neither to the main place of work nor to the category (ГУ ПФУ в Чернівецькій області,
/// 23.02.2026), so an external combined job at 0,5 gets 1 too.
fn part_time(emp: &Employee, tl: &Timeline, month: Period) -> bool {
    emp.part_time
        || tl
            .clip(month.first_day(), month.last_day())
            .iter()
            .any(|(_, _, t)| t.rate < WorkRate::new(Decimal::ONE))
}

/// The wages accrued after a dismissal are a row of the month they are for with КТН 1 (Порядок № 4,
/// Д1 графа 09: «для осіб, яким після звільнення з роботи нараховано заробітну плату (дохід) за
/// відпрацьований час»). It has no days: they were stated in the report of that month. The time of
/// an absence entered late stays the row it was.
pub(super) fn mark_pay_after_dismissal(
    rows: &mut [Draft],
    staff: &Staff<'_, '_>,
    p: Period,
) -> Result<()> {
    for draft in rows {
        let wage = is_wage(&draft.row.category, &draft.row.accrual_type);
        if !draft.is_past(p) || !wage || draft.cause == Cause::Time {
            continue;
        }
        let row = &mut draft.row;
        if row.accrued.is_positive() && dismissed_before(&staff.get(&row.employee)?.tl, p) {
            row.accrual_type = "1".to_string();
            row.employed_days = 0;
            row.unpaid_days = 0;
        }
    }
    Ok(())
}

/// A decrease of an earlier month's wages (a recalculation that lowers that month's ESV base, an
/// error found by the payer) is a Д1 row of the corrected month with КТН 3 and sums without a minus
/// (Порядок № 4, Д1 графа 09: «3 — сума заробітної плати (доходу), нарахована у попередніх звітних
/// (податкових) періодах …, на яку … платником єдиного внеску самостійно зменшено зайво нараховану
/// суму єдиного внеску»; negative sums are allowed only for the recalculations of vacation, sick
/// and maternity pay, so the КТН 10 and КЗО 29 / 36 / 42 / 43 rows keep their sign). Розділ I: the
/// row is not of the reporting period (рядки 1–3 are «сума … графи 16 / 20 додатка Д1 … за звітний
/// період»), its ESV is рядок 6.1 («на підставі даних з графи 20 додатку Д1 … з кодом типу
/// нарахувань 3») and рядок 7 = 3 + 4 − 6. No days in labour relations: they were stated in the
/// report of that month.
///
/// A decrease of an earlier month's worked time by a vacation, sickness or maternity leave posted
/// after its payroll (the row of [`Cause::Time`], with the absence document as its source) is the
/// recalculation «пов'язан[а] з уточненням кількості відпрацьованого часу у зв'язку з відпусткою,
/// тимчасовою непрацездатністю, … вагітністю та пологами»: the negative row without КТН that the
/// Порядок allows. Every other decrease (a salary order, an error) is КТН 3, also in a month that
/// has sick or vacation pay (the cause of the row decides, not the month's other rows).
pub(super) fn turn_decreases(
    rows: &mut [Draft],
    section1: &mut BTreeMap<String, Amount>,
    p: Period,
) {
    for draft in rows {
        let allowed_negative = draft.cause == Cause::Time || is_benefit(&draft.row.category);
        if !draft.is_past(p) || allowed_negative {
            continue;
        }
        let row = &mut draft.row;
        if !row.accrual_type.is_empty() || !row.accrued.is_negative() {
            continue;
        }
        *section1.entry(row.esv_row.clone()).or_insert(Amount::ZERO) -= row.accrued;
        row.turn_into_decrease();
        row.employed_days = 0;
        row.unpaid_days = 0;
    }
}
