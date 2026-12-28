//! Report `hr.reservation_check` «Контроль критеріїв бронювання»: checks the employees reserved on
//! a date against the salary criteria of reservation (Порядок бронювання, постанова КМУ від
//! 27.01.2023 № 76, абз. 3 п. 8: the accrued monthly salary is at least the dated multiple of the
//! minimum wage; Критерії, абз. 3 пп. 6 п. 2: the average salary of the enterprise for the last
//! calendar month).

use chrono::NaiveDate;
use module_sdk_ledger::Severity;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::ColumnKey;
use module_sdk_ledger::typed::{FieldSet, Ref, ReportParams, ReportRowValues};

use crate::domain::text::{OrBlank, fmt_amount, fmt_date};
use crate::hr::documents::reservation::RESERVATION_STATUSES;
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::catalogs::person::{MilitaryCategory, military_row_on};
use crate::hr::model::norms::keys as norms;
use crate::hr::model::work_rate::WorkRate;
use crate::hr::queries::employment::{Absences, Timeline};
use crate::hr::queries::military::{
    ReservationState, combat_territory, comma, exemption_of, label, min_wage_on, month_salary,
    person_item, reservation_on, reserved_share, salary_threshold, share_text, threshold_of,
};
use crate::hr::reports::common::{OrgParams, read_params};
use crate::model::settings::EXPIRING_SOON_DAYS;
use crate::payroll::AccruedPay;

/// The parameters of «Контроль критеріїв бронювання»: the month.
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct ReservationCheckParams {
    #[field(flatten)]
    pub org: OrgParams,
    #[field(label = "Місяць")]
    pub period: Period,
    /// The date on which the enterprise criterion is checked: the multiple, the minimum wage and
    /// the period of the average are taken as of this date (Критерії, абз. 3 пп. 6 п. 2: «за
    /// останній календарний місяць» / квартал before it).
    #[field(
        label = "Станом на",
        hint = "Типово — перше число місяця, наступного за місяцем звіту: тоді місяць звіту і є «останній календарний місяць» Критеріїв. Коефіцієнт, мінімальна зарплата і період середньої зарплати підприємства — на цю дату"
    )]
    pub as_of: Option<NaiveDate>,
}

/// A report row: a reserved employee checked against the criteria, or an enterprise total (its
/// average salary, the quota). A zero amount is left blank.
#[derive(module_sdk_ledger::typed::ReportRow, Debug, Clone, PartialEq, Default)]
pub struct ReservationCheckRow {
    #[column(label = "Працівник")]
    pub name: String,
    #[column(label = "Стан бронювання")]
    pub status: Option<String>,
    #[column(label = "Рішення про критичність")]
    pub decision: Option<String>,
    #[column(label = "Відстрочка до")]
    pub valid_to: Option<NaiveDate>,
    #[column(label = "Нараховано за місяць")]
    pub salary: Option<Amount>,
    #[column(label = "Поріг")]
    pub threshold: Option<Amount>,
    /// The result in words ([`result_word`]); its code is the cell `state` without a column.
    #[column(label = "Результат")]
    pub state_name: String,
    #[column(label = "Пояснення")]
    pub state_label: String,
}

/// The result code of a row (`ok`, `low`, `expiring`, `expired`, `exempt`). It is a cell without a
/// column, for the cases, the API and the «Критерії бронювання» indicator; the «Результат» column
/// says it in words.
pub const STATE: ColumnKey<String> = ColumnKey::flow("state");

/// The tone of a result code, the same as on the tiles (worded by [`Severity::state_word`]); `ok`
/// has none.
fn result_tone(code: &str) -> Option<Severity> {
    match code {
        "expired" => Some(Severity::Error),
        "low" | "expiring" => Some(Severity::Warning),
        "exempt" => Some(Severity::Info),
        _ => None,
    }
}

/// The word shown in the «Результат» column: the tone in words, or «Відповідає» when the criteria
/// are met.
fn result_word(code: &str) -> String {
    match result_tone(code) {
        Some(t) => t.state_word(),
        // `ok`: the criteria are met, no tone
        None => "Відповідає",
    }
    .to_string()
}

/// The row of the report with the code of its result and the colour of the word.
fn result_row(cells: &ReservationCheckRow, code: &str) -> ReportRow {
    let row = ReportRow::of(0, cells).put(&STATE, &code.to_string());
    match result_tone(code) {
        Some(t) => row.tone(ReservationCheckRow::F.state_name.name(), t),
        None => row,
    }
}

/// The row with a click that opens the document of the reservation.
fn with_reservation(row: ReportRow, st: &ReservationState) -> ReportRow {
    match st.doc {
        Some(d) => row.drill(ReservationCheckRow::F.name, Drill::document(d)),
        None => row,
    }
}

/// A money cell of a flow column: a zero is left blank (`ReportRow::amount`).
fn flow(a: Amount) -> Option<Amount> {
    (!a.is_zero()).then_some(a)
}

/// `hr.reservation_check` «Контроль критеріїв бронювання».
pub struct ReservationCheck;

impl Report for ReservationCheck {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of("hr.reservation_check", "Контроль критеріїв бронювання")
            .params(ReservationCheckParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: ReservationCheckParams = read_params(params)?;
        let (org, period) = (p.org.id(), p.period);
        let (mult, threshold) = salary_threshold(ctx, period)?;
        let mut result = ReportResult::new(
            "Контроль критеріїв бронювання",
            format!(
                "{}; поріг зарплати заброньованого — {} МЗП = {} (абз. 3 п. 8 Порядку бронювання, постанова КМУ № 76)",
                period.label_ua(),
                comma(mult),
                fmt_amount(threshold)
            ),
            ReservationCheckRow::columns(),
        );
        let check = MonthCheck::load(ctx, &org, period)?;
        let mut census = Census::default();
        for emp in Employee::list(ctx, &org)? {
            let row = if emp.employment.is_contractor() {
                check.contractor_row(&emp)?
            } else {
                check.employee_row(&emp, &mut census)?
            };
            result.rows.extend(row);
        }
        let as_of = match p.as_of {
            Some(d) => d,
            None => period.next().first_day(),
        };
        result
            .rows
            .extend(enterprise_row(ctx, &org, as_of, &census)?);
        result
            .rows
            .extend(quota_row(ctx, period.last_day(), &census)?);
        Ok(result)
    }
}

/// What the employees of the month add up to: the quota and the criterion of the enterprise read
/// it.
#[derive(Default)]
struct Census {
    /// The employees liable for military service.
    liable: i64,
    /// The granted reservations.
    reserved: i64,
    /// Whether a granted reservation is by a decision for a territory of hostilities.
    any_combat: bool,
    /// The decisions of the granted reservations: the criterion of the enterprise follows them.
    decisions: Vec<Id>,
}

impl Census {
    fn add_granted(&mut self, decision: Option<Id>, in_combat: bool) {
        self.reserved += 1;
        self.any_combat |= in_combat;
        if let Some(d) = decision
            && !self.decisions.contains(&d)
        {
            self.decisions.push(d);
        }
    }
}

/// The check of the reserved employees for a month.
struct MonthCheck<'a> {
    ctx: &'a ReadCtx<'a>,
    org: &'a Id,
    period: Period,
    /// The accrued salary of the employees.
    salaries: Vec<(Id, Amount)>,
    /// The absences of the month alone, selected by the key of their end dates.
    absences: Absences,
    /// «Відстрочка спливає»: within the setting of the horizon (30 days by default).
    soon: NaiveDate,
}

impl<'a> MonthCheck<'a> {
    fn load(ctx: &'a ReadCtx<'a>, org: &'a Id, period: Period) -> Result<Self> {
        let end = period.last_day();
        Ok(MonthCheck {
            ctx,
            org,
            period,
            salaries: month_salary(ctx, org, period)?,
            soon: dates::add_days(end, EXPIRING_SOON_DAYS.get(ctx)?.get()),
            absences: Absences::load_window(ctx, org, period.first_day(), Some(end))?,
        })
    }

    /// The row of an employee with a reservation on the last day of the month; the census counts
    /// every employee of the month.
    fn employee_row(&self, emp: &Employee, census: &mut Census) -> Result<Option<ReportRow>> {
        let (ctx, org) = (self.ctx, self.org);
        let (start, end) = (self.period.first_day(), self.period.last_day());
        let tl = Timeline::load(ctx, org, emp)?;
        if !tl.employed_any(start, end) {
            return Ok(None);
        }
        if military_row_on(&person_item(ctx, emp)?, end)?
            .and_then(|m| m.category)
            .is_some_and(MilitaryCategory::is_liable)
        {
            census.liable += 1;
        }
        let Some(st) = reservation_on(ctx, org, emp.reference(), end)? else {
            return Ok(None);
        };
        if st.status == "CANCELLED" {
            return Ok(None);
        }

        // Under абз. 4 п. 8 Порядку № 76 (постанова № 692) the norm
        // `hr.reservation_mult_exceptions` gives the multiple for an enterprise on a territory of
        // hostilities.
        let in_combat = combat_territory(ctx, st.decision)?;
        if st.status == "GRANTED" {
            census.add_granted(st.decision, in_combat);
        }

        // Under абз. 3 п. 8 Порядку № 76 the threshold does not apply to exempt enterprises (a
        // resident of Дія Сіті, the kinds of `hr.reservation_salary_exemptions` marked in the
        // decision); the coefficient 2,5 of абз. 4 is the norm `hr.reservation_mult_exceptions`.
        let exempt = exemption_of(
            ctx,
            org,
            st.decision.map(Ref::new),
            start,
            end,
            norms::ReservationCriterion::Salary,
        )?;
        let judged = Judged {
            salary: self.salary_of(&emp.id),
            threshold: threshold_of(ctx, self.period, st.decision)?,
            full_month: self.worked_full_month(emp, &tl),
            exempt,
        };
        let (state, text) = self.result_of(&st, &judged);

        let cells = ReservationCheckRow {
            name: emp.name.clone(),
            status: Some(label(RESERVATION_STATUSES, &st.status)),
            decision: Some(self.decision_name(&st)?),
            valid_to: st.valid_to,
            salary: flow(judged.salary),
            // An exempt enterprise has no threshold.
            threshold: match judged.exempt {
                Some(_) => None,
                None => flow(judged.threshold),
            },
            state_name: result_word(state),
            state_label: text,
        };
        Ok(Some(with_reservation(result_row(&cells, state), &st)))
    }

    /// The row of a reserved gig specialist: the state, the decision and the term. It has no salary
    /// and no threshold, and the census leaves it out: the quota counts the employees under
    /// employment contracts (a temporary reading of the Порядок).
    fn contractor_row(&self, emp: &Employee) -> Result<Option<ReportRow>> {
        let (start, end) = (self.period.first_day(), self.period.last_day());
        if !Timeline::load(self.ctx, self.org, emp)?.employed_any(start, end) {
            return Ok(None);
        }
        let Some(st) = reservation_on(self.ctx, self.org, emp.reference(), end)? else {
            return Ok(None);
        };
        if st.status == "CANCELLED" {
            return Ok(None);
        }

        let (state, term) = match st.valid_to {
            Some(v) if v < start => (
                "expired",
                format!("строк відстрочки минув {}; ", fmt_date(v)),
            ),
            Some(v) if v <= self.soon => {
                ("expiring", format!("відстрочка спливає {}; ", fmt_date(v)))
            }
            _ => ("ok", String::new()),
        };
        let cells = ReservationCheckRow {
            name: emp.name.clone(),
            status: Some(label(RESERVATION_STATUSES, &st.status)),
            decision: Some(self.decision_name(&st)?),
            valid_to: st.valid_to,
            state_name: result_word(state),
            state_label: format!(
                "{term}гіг-контракт: у квоті заброньованих і середній зарплаті не враховано, поріг зарплати не перевіряється"
            ),
            ..ReservationCheckRow::default()
        };
        Ok(Some(with_reservation(result_row(&cells, state), &st)))
    }

    fn decision_name(&self, st: &ReservationState) -> Result<String> {
        Ok(st
            .decision
            .map(|d| self.ctx.repr(&d.to_string()))
            .transpose()?
            .or_blank())
    }

    /// The salary accrued to an employee for the month; one without accruals has none.
    fn salary_of(&self, employee: &Id) -> Amount {
        self.salaries
            .iter()
            .filter(|(e, _)| e == employee)
            .map(|(_, salary)| *salary)
            .sum()
    }

    /// Whether the employee worked the month in full: employed throughout, at a full rate at its
    /// end, without absences.
    fn worked_full_month(&self, emp: &Employee, tl: &Timeline) -> bool {
        let (start, end) = (self.period.first_day(), self.period.last_day());
        tl.employed_throughout(start, end)
            && tl
                .terms_on(end)
                .map(OnDate::into_value)
                .is_some_and(|t| t.rate >= WorkRate::FULL)
            && !self
                .absences
                .of(&emp.id)
                .any(|a| a.from <= end && a.to >= start)
    }

    /// The code of the result and its explanation. The threshold stays full in a month with an
    /// absence (sick leave, vacation, unpaid leave) or part-time work, because п. 8 Порядку № 76
    /// gives no proportion.
    fn result_of(&self, st: &ReservationState, judged: &Judged) -> (&'static str, String) {
        let granted = st.status == "GRANTED";
        match st.valid_to {
            Some(v) if v < self.period.first_day() => {
                ("expired", format!("строк відстрочки минув {}", fmt_date(v)))
            }
            _ if let Some(kind) = judged.exempt.as_ref().filter(|_| granted) => (
                "exempt",
                format!(
                    "виняток, абз. 3 п. 8 Порядку № 76: {kind} — поріг зарплати не застосовується"
                ),
            ),
            _ if granted && judged.salary < judged.threshold => (
                "low",
                format!(
                    "зарплата {} менша за поріг {}: ризик анулювання бронювання{}",
                    fmt_amount(judged.salary),
                    fmt_amount(judged.threshold),
                    if judged.full_month {
                        ""
                    } else {
                        " (місяць неповний або неповна ставка: п. 8 Порядку № 76 пропорції не дає)"
                    }
                ),
            ),
            Some(v) if v <= self.soon => {
                ("expiring", format!("відстрочка спливає {}", fmt_date(v)))
            }
            _ => ("ok", String::new()),
        }
    }
}

/// What the salary criterion of a reserved employee is judged by.
struct Judged {
    salary: Amount,
    threshold: Amount,
    full_month: bool,
    /// The kind of the exemption from the threshold.
    exempt: Option<String>,
}

/// The enterprise criterion: the average salary of the insured employees for the last calendar
/// month (Критерії, абз. 3 пп. 6 п. 2, постанова № 76; 3 МЗП з 02.06.2026 — постанова № 692). None
/// before 23.11.2024, when it did not exist (`hr.reservation_avg_salary_mult` «не діє», постанова
/// КМУ № 1332), and when no salary is accrued. The day `as_of` («Станом на») sets its multiple, the
/// minimum wage and the period of the average (`hr.reservation_avg_salary_period`).
fn enterprise_row(
    ctx: &ReadCtx<'_>,
    org: &Id,
    as_of: NaiveDate,
    census: &Census,
) -> Result<Option<ReportRow>> {
    let (Some(avg_mult), Some(period)) = (
        norms::RESERVATION_AVG_SALARY_MULT.on(ctx, as_of)?,
        norms::RESERVATION_AVG_SALARY_PERIOD.on(ctx, as_of)?,
    ) else {
        return Ok(None);
    };
    let avg_mult = match norms::reservation_mult_exception(
        ctx,
        as_of,
        norms::ReservationException::CombatTerritory,
        norms::ReservationCriterion::AvgSalary,
    )? {
        Some(m) if census.any_combat => m.decimal(),
        Some(_) | None => avg_mult.exact().decimal(),
    };
    let regional = regional_criterion(ctx, org, as_of, &census.decisions)?;
    let fund = WageFund::load(ctx, org, &averaged_months(period, as_of))?;
    let mzp = min_wage_on(ctx, as_of)?;

    let name = "Середня зарплата підприємства".to_string();
    let (code, cells) = if let Some(kind) = regional {
        let cells = ReservationCheckRow {
            name,
            state_name: result_word("exempt"),
            state_label: format!(
                "станом на {}: {kind} — критерій середньої зарплати інший: не менше середньої заробітної плати в регіоні за IV квартал 2021 р. за даними Держстату (абз. 2 пп. 6 п. 2 Критеріїв, постанова КМУ № 76); програма його не перевіряє",
                fmt_date(as_of)
            ),
            ..ReservationCheckRow::default()
        };
        ("exempt", cells)
    } else if fund.persons > 0 {
        let threshold = Amount::new(mzp.decimal() * avg_mult);
        // The average with two decimals, as shown. **(unverified)**: using the unrounded average is
        // proposed.
        let average = Amount::new(fund.total().decimal() / Decimal::from(fund.persons));
        let code = if average < threshold { "low" } else { "ok" };
        let cells = ReservationCheckRow {
            name,
            salary: flow(average),
            threshold: flow(threshold),
            state_name: result_word(code),
            state_label: format!(
                "станом на {}: за податковим розрахунком (рядки 1.1 + 1.3 + 1.4) / рядок 092 = ({} + {} + {}) / {}; поріг {} МЗП (абз. 3 пп. 6 п. 2 Критеріїв, постанова КМУ № 76; склад — лист Мінекономіки від 10.08.2026 № 2713-08/975, у переказі)",
                fmt_date(as_of),
                fmt_amount(fund.wages),
                fmt_amount(fund.sick_employer),
                fmt_amount(fund.sick_pfu),
                fund.persons,
                comma(avg_mult)
            ),
            ..ReservationCheckRow::default()
        };
        (code, cells)
    } else {
        return Ok(None);
    };

    Ok(Some(result_row(&cells, code).style(RowStyle::Total)))
}

/// The state-owned, energy and the like enterprises have the criterion of the average salary in the
/// region for IV quarter 2021 instead (абз. 2 пп. 6 п. 2 Критеріїв): the kind of the first decision
/// that names one.
fn regional_criterion(
    ctx: &ReadCtx<'_>,
    org: &Id,
    as_of: NaiveDate,
    decisions: &[Id],
) -> Result<Option<String>> {
    for d in decisions {
        let kind = exemption_of(
            ctx,
            org,
            Some(Ref::new(*d)),
            as_of,
            as_of,
            norms::ReservationCriterion::AvgSalary,
        )?;
        if kind.is_some() {
            return Ok(kind);
        }
    }
    Ok(None)
}

/// The months of the average on `as_of`: until 04.03.2025, the last calendar quarter ended before
/// it, with the sums and counts of its three months (unverified: the letter speaks of a month);
/// from 05.03.2025, the last calendar month.
fn averaged_months(period: norms::ReservationAvgSalaryPeriod, as_of: NaiveDate) -> Vec<Period> {
    let last = Period::of(as_of).prev();
    match period {
        norms::ReservationAvgSalaryPeriod::Month => vec![last],
        norms::ReservationAvgSalaryPeriod::Quarter => {
            let end = if last.is_quarter_end() {
                last
            } else {
                last.quarter_start().prev()
            };
            let start = end.quarter_start();
            std::iter::successors(Some(start), |m| (*m < end).then(|| m.next())).collect()
        }
    }
}

/// The data of the monthly tax report that the average salary is computed from. The accepted method
/// follows the letter of Мінекономіки від 10.08.2026 № 2713-08/975 (known from a retelling):
/// (рядок 1.1 «заробітна плата» + 1.3 «перші 5 днів тимчасової непрацездатності» + 1.4 «допомога по
/// тимчасовій непрацездатності за рахунок ПФУ») / рядок 092 «кількість працівників, яким нараховано
/// заробітну плату» (Порядок № 4 у ред. наказу № 243, розд. II п. 1; the program puts the same rows
/// into J0500111, `payroll::regforms`).
#[derive(Default)]
struct WageFund {
    /// Рядок 1.1.
    wages: Amount,
    /// Рядок 1.3.
    sick_employer: Amount,
    /// Рядок 1.4.
    sick_pfu: Amount,
    /// Рядок 092.
    persons: i64,
}

impl WageFund {
    fn load(ctx: &ReadCtx<'_>, org: &Id, months: &[Period]) -> Result<Self> {
        let mut fund = WageFund::default();
        for m in months {
            let pay = AccruedPay::read(ctx, org, *m)?;
            // A row without accruals is not in the map: its sum is zero.
            let row = |code: &str| -> Amount {
                pay.section1
                    .iter()
                    .filter(|(k, _)| k.as_str() == code)
                    .map(|(_, a)| *a)
                    .sum()
            };
            fund.wages += row("1.1");
            fund.sick_employer += row("1.3");
            fund.sick_pfu += row("1.4");
            fund.persons += pay.wage_persons;
        }
        Ok(fund)
    }

    fn total(&self) -> Amount {
        self.wages + self.sick_employer + self.sick_pfu
    }
}

/// The quota of абз. 1 п. 8 Порядку № 76 (`hr.reservation_quota_percent`, 50 %; «не діє» before the
/// Порядок). None without employees liable for military service.
fn quota_row(ctx: &ReadCtx<'_>, on: NaiveDate, census: &Census) -> Result<Option<ReportRow>> {
    let quota = norms::RESERVATION_QUOTA_PERCENT.on(ctx, on)?;
    let Census {
        liable, reserved, ..
    } = census;
    let Some(share) = reserved_share(*reserved, *liable) else {
        return Ok(None);
    };
    let code = if quota.is_some_and(|q| share > q) {
        "low"
    } else {
        "ok"
    };
    let cells = ReservationCheckRow {
        name: "Квота заброньованих".into(),
        state_name: result_word(code),
        state_label: format!(
            "заброньовано {reserved} з {liable} військовозобов'язаних ({}); межа {} % (абз. 1 п. 8 Порядку № 76; винятки абз. 8–23 п. 5 і рішення органу за абз. 2 п. 8 програма не застосовує). З 03.07.2026 сумісники й особи з відстрочкою з інших причин враховуються лише за місцем роботи з найбільшим строком трудових відносин (абз. 3 п. 12); перевищення — заява про анулювання протягом 10 робочих днів (п. 9-2)",
            share_text(share),
            quota.map_or_else(|| "—".to_string(), |q| comma(q.value()))
        ),
        ..ReservationCheckRow::default()
    };
    Ok(Some(result_row(&cells, code).style(RowStyle::Total)))
}
