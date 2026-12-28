//! Document `payroll.sick_leave` «Тимчасова непрацездатність» (листок непрацездатності). It has no
//! movements: the monthly payroll of the month in which it is closed accrues the sick pay, both the
//! employer's days and the days at the expense of the Pension Fund (Дт 378 Кт 663). Its form shows
//! the average earnings, the amounts to be accrued and the sum of the заява-розрахунок to the Fund.

pub mod print {
    pub mod sick_leave_calc;
}

mod checks;
pub(crate) mod full_pay;
pub(crate) mod lighter;
mod pay;
mod preview;
use checks::*;
pub(crate) use checks::{
    assignment_late_warning, cause_label, check_tenure, short_tenure_warning, unaccrued_base_error,
    under_a_month_text,
};

use chrono::NaiveDate;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::explain::text;
use module_sdk_ledger::field_states::FieldState;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kernel::trace::{Calc, Reason, Source, Unit, Val, Value};
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::meta::derived::Derived;
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::FieldValue;

use crate::domain::average_stamp::{self, CalcWarnings};
use crate::hr::calendar_days;
use crate::hr::offered_sick_percent;
use crate::hr::{Timeline, doc_types};
use crate::hr::{average_gap_warning, check_absence, load_employee_opt, preview_inputs};
use crate::payroll::calc::average::{AverageInputs, AverageResult, PaidAverage};
use crate::payroll::calc::sick::month_part_t;
pub(crate) use crate::payroll::calc::sick::sick_case_of;
use crate::payroll::domain::rules;
use crate::payroll::domain::rules::average::avg_reasons as r;
use crate::payroll::domain::rules::average::benefit_params as bp;
use crate::payroll::explain::average as rule;
use crate::payroll::model::catalogs::accrual_kind::SickPercent;
use crate::payroll::model::rates;
use crate::payroll::registers::payroll_accruals::history_bound;
use crate::payroll::rules::benefit_month;
use crate::payroll::rules::notices::PayrollDocNotice as N;
use crate::payroll::rules::notices::PayrollNotice;
use module_sdk_ledger::kernel::Days as DayCount;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kinds::Employee;
use module_sdk_ledger::notice::{Notice, NoticeCatalog};
use module_sdk_ledger::typed::{
    AnyDocRef, DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldEnum, FieldId, Ref,
    TypedRow,
};

module_sdk_ledger::document_kind!(
    /// «Тимчасова непрацездатність».
    pub SickLeave = crate::hr::doc_types::SICK_LEAVE
);

/// «Тимчасова непрацездатність» (листок непрацездатності).
pub struct SickLeaveType;

module_sdk_ledger::typed_document!(
    SickLeave => header = SickLeaveHeader, tables = SickLeaveTables, totals = SickLeaveTotals
);

/// The table parts of «Тимчасова непрацездатність».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct SickLeaveTables {
    #[table(label = "Легша робота за місяцями")]
    pub lighter_work: Vec<LighterWorkLine>,
}

/// The benefit of a month of the lighter work (ч. 8 ст. 15 Закону № 1105-XIV), computed by the
/// fill ([`lighter`]).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct LighterWorkLine {
    #[field(label = "Місяць", read_only)]
    pub month: Period,
    #[field(label = "З", read_only)]
    pub from: NaiveDate,
    #[field(label = "По", read_only)]
    pub to: NaiveDate,
    #[field(label = "Днів", read_only)]
    pub days: i64,
    #[field(
        label = "За загальними правилами",
        read_only,
        hint = "Середньоденна × відсоток стажу × календарні дні легшої роботи"
    )]
    pub benefit_by_rules: Amount,
    #[field(
        label = "Зарплата за легшу роботу",
        read_only,
        hint = "З проведених розрахунків зарплати: за дні легшої роботи цього місяця, з преміями й індексацією"
    )]
    pub wages: Amount,
    #[field(
        label = "Не більше ніж",
        read_only,
        hint = "Середньоденна × календарні дні мінус зарплата за легшу роботу: разом із нею допомога не перевищує попередньої зарплати (ч. 8 ст. 15 Закону № 1105-XIV)"
    )]
    pub benefit_max: Amount,
    #[field(label = "Сума допомоги", read_only)]
    pub amount: Amount,
}

/// The cause of a temporary disability: who pays the first days (ст. 15, 22 Закону № 1105-XIV).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SickCause {
    #[value(code = "ILLNESS", label = "Загальне захворювання")]
    Illness,
    #[value(code = "INJURY", label = "Травма, не пов'язана з виробництвом")]
    Injury,
    #[value(code = "CARE", label = "Догляд за хворим членом сім'ї")]
    Care,
    #[value(code = "CHILD_CARE", label = "Догляд за хворою дитиною до 14 років")]
    ChildCare,
    /// ЕЛН code 4 (Порядок № 28-1, дод. 1, примітка 3): care of a child under 3, or of a child with
    /// a disability under 18, when the mother or another person who looks after the child is ill.
    /// The Fund pays from the first day (this is not п. 1 or 7 ч. 1 ст. 15 Закону № 1105-XIV).
    #[value(
        code = "CHILD_UNDER3_CARE",
        label = "Догляд за дитиною до 3 років (з інвалідністю — до 18) у разі хвороби матері"
    )]
    ChildUnder3Care,
    /// П. 5 ч. 1, ч. 10 ст. 15 Закону № 1105-XIV: care of a child under 14, or of a child with a
    /// disability under 18, while the child gets rehabilitation. The Fund pays from the first day
    /// for the whole period, without the 14 days of ч. 3.
    #[value(
        code = "CHILD_REHABILITATION_CARE",
        label = "Догляд за дитиною на період реабілітаційної допомоги"
    )]
    ChildRehabilitationCare,
    /// П. 9 ч. 1, ч. 9 ст. 15 Закону № 1105-XIV: prosthetics and orthotics in an in-patient
    /// hospital. The Fund pays from the first day for the whole stay.
    #[value(
        code = "PROSTHETICS_INPATIENT",
        label = "Протезування з поміщенням у стаціонар протезно-ортопедичного підприємства"
    )]
    ProstheticsInpatient,
    /// П. 8 ч. 1, ч. 8 ст. 15 Закону № 1105-XIV: a temporary transfer by a medical certificate to a
    /// lighter, lower-paid work. The employee works; the Fund tops the wages up from the first day
    /// for at most two months ([`crate::payroll::calc::lighter_work`]).
    #[value(
        code = "LIGHTER_WORK",
        label = "Переведення на легшу, нижчеоплачувану роботу"
    )]
    LighterWork,
    /// П. 7 ч. 1 ст. 15 Закону № 1105-XIV: the employer pays the first 5 days.
    #[value(
        code = "QUARANTINE",
        label = "Самоізоляція, обсервація під час карантину"
    )]
    Quarantine,
    /// Карантин (протиепідемічні заходи): Фонд з першого дня (перевірити пункт ч. 1 ст. 15).
    #[value(code = "EPIDEMIC", label = "Карантин (протиепідемічні заходи)")]
    Epidemic,
    #[value(code = "OCCUPATIONAL", label = "Професійне захворювання")]
    Occupational,
    #[value(code = "WORK_ACCIDENT", label = "Нещасний випадок на виробництві")]
    WorkAccident,
}

impl SickCause {
    /// The cause for a stored code. An empty code means an illness (the default of the document).
    /// `None` for a code that is not in the list (the typed check of the document rejects such a
    /// code).
    pub fn of_code(code: &str) -> Option<Self> {
        if code.is_empty() {
            Some(Self::Illness)
        } else {
            <Self as FieldEnum>::parse(code)
        }
    }

    /// Whether the incapacity is an insured case of the accident insurance: an accident at work or
    /// an occupational disease. The benefit is 100 % of the average regardless of the tenure, and
    /// the employer of the accident pays its first days (абз. 3 ч. 3 ст. 36 Закону № 1105-XIV).
    pub fn is_work_injury(self) -> bool {
        matches!(self, Self::Occupational | Self::WorkAccident)
    }

    /// Whether the employer pays the first five days of the incapacity. Закон № 1105-XIV, ч. 2 ст. 15:
    /// «Оплата перших п'яти днів тимчасової непрацездатності у випадках, зазначених у пунктах 1 і 7
    /// частини першої цієї статті, здійснюється за рахунок коштів роботодавця», where п. 1 is
    /// «захворювання або травма, не пов'язана з нещасним випадком на виробництві» and п. 7 is
    /// «самоізоляція, обсервація під час карантину». The Fund pays from the first day for care of a
    /// sick child (ч. 3 ст. 15) or of a sick family member, «карантин (протиепідемічні заходи)»,
    /// prosthetics in an in-patient hospital (ч. 9) and care of a child in rehabilitation (ч. 10);
    /// an accident at work and an occupational disease have their own days
    /// ([`Self::is_work_injury`]).
    pub fn employer_pays_first_days(self) -> bool {
        match self {
            Self::Illness | Self::Injury | Self::Quarantine => true,
            Self::Care
            | Self::ChildCare
            | Self::ChildUnder3Care
            | Self::ChildRehabilitationCare
            | Self::ProstheticsInpatient
            | Self::LighterWork
            | Self::Epidemic
            | Self::Occupational
            | Self::WorkAccident => false,
        }
    }

    /// The cause code in the Електронний реєстр листків непрацездатності (Порядок № 28-1, дод. 1,
    /// примітки 3, 5, 8): 1 is «захворювання або травма, не пов'язані з нещасним випадком на
    /// виробництві». Примітка 3 names no code for the care of a child in rehabilitation, so it is
    /// empty: the accountant copies it from the certificate.
    pub fn eln_code(self) -> &'static str {
        match self {
            Self::ChildRehabilitationCare => "",
            Self::ProstheticsInpatient => "10",
            // Known from a retelling of the list, not from its official text.
            Self::LighterWork => "8",
            Self::Illness | Self::Injury => "1",
            Self::ChildCare => "3",
            Self::ChildUnder3Care => "4",
            Self::Care => "5",
            Self::Epidemic => "6",
            Self::Quarantine => "7",
            Self::WorkAccident => "11",
            Self::Occupational => "12",
        }
    }
}

/// The profession of an insured person on self-isolation or observation (ч. 2 ст. 24, since
/// 01.01.2023 ч. 2 ст. 17 Закону № 1105-XIV). It gives the full benefit regardless of the tenure to
/// a medical worker since 19.05.2020 and to a rehabilitation specialist since 01.01.2023 (the norm
/// `payroll.sick_isolation_rule`).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IsolationProfession {
    #[value(code = "MEDICAL", label = "Медичний працівник")]
    Medical,
    #[value(code = "REHABILITATION", label = "Фахівець з реабілітації")]
    Rehabilitation,
}

/// The benefit of a self-isolation, observation regardless of the insurance tenure on the first
/// day of the incapacity ([`isolation_pay`]).
#[derive(Debug, Clone, PartialEq)]
pub enum IsolationPay {
    /// Not a self-isolation, the rule is not in force, or a specialist of a Дія Сіті resident: the
    /// percent of an ordinary sick leave.
    Tenure,
    /// The percentage from the norm, with its source. `warning` is set when no quarantine of the
    /// Cabinet of Ministers is in force on that day (the text of the law in force does not require
    /// one).
    Percent {
        percent: module_sdk_ledger::kernel::Percent,
        source: Source,
        warning: Option<String>,
    },
    /// The rule in force requires a quarantine of the Cabinet of Ministers, but there is none: the
    /// percentage by tenure applies, with a warning.
    NoQuarantine { warning: String },
}

/// The benefit for self-isolation or observation (cause `QUARANTINE`) on `start`, the first day of
/// the incapacity: ч. 2 ст. 24 Закону № 1105-XIV as amended by Закон № 533-IX (since 18.03.2020,
/// 50 % for everyone) and Закон № 587-IX (since 19.05.2020, 100 % for medical workers); since
/// 01.01.2023, ч. 2 ст. 17 as amended by Закон № 2620-IX (also for rehabilitation specialists);
/// since 01.10.2023, as amended by Закон № 3302-IX («на період дії карантину, встановленого
/// Кабінетом Міністрів України»). The rule, the percentages and the quarantine are dated norms
/// (`payroll.sick_isolation_rule`, `payroll.sick_isolation_percent`,
/// `payroll.sick_isolation_full_percent`, `payroll.kmu_quarantine`). A specialist of a Дія Сіті
/// resident is paid as for any other cause, that is, the salary the contributions were paid from
/// (the end of the same ч. 2, Закон № 1667-IX), with or without a quarantine.
pub fn isolation_pay(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    emp: Option<&crate::hr::Employee>,
    start: NaiveDate,
    cause: &str,
    profession: Option<IsolationProfession>,
) -> Result<IsolationPay> {
    use crate::payroll::model::norms::{
        IsolationRule, KMU_QUARANTINE, SICK_ISOLATION_FULL_PERCENT, SICK_ISOLATION_PERCENT,
        SICK_ISOLATION_RULE,
    };
    if cause != SickCause::Quarantine.code() {
        return Ok(IsolationPay::Tenure);
    }
    if let Some(emp) = emp
        && full_pay::is_resident_specialist(ctx, emp, start)?
    {
        return Ok(IsolationPay::Tenure);
    }
    let Some((rule, rule_v)) = SICK_ISOLATION_RULE.version(ctx, start)? else {
        return Ok(IsolationPay::Tenure);
    };
    let quarantine = KMU_QUARANTINE.in_force(ctx, start)?;
    let full = match rule {
        IsolationRule::CovidAll => false,
        IsolationRule::CovidMedics => profession == Some(IsolationProfession::Medical),
        IsolationRule::CovidMedicsRehab | IsolationRule::QuarantineOnly => profession.is_some(),
    };
    let key = if full {
        SICK_ISOLATION_FULL_PERCENT
    } else {
        SICK_ISOLATION_PERCENT
    };
    // Before 18.03.2020 (Закон № 533-IX; for medics, before 19.05.2020, Закон № 587-IX) the
    // percentage is not in force, so self-isolation is paid by the scale of the insurance tenure.
    let Some((percent, source)) = crate::payroll::model::norms::sourced(ctx, key, start)? else {
        return Ok(IsolationPay::Tenure);
    };
    let pct = percent.value().normalize().to_string().replace('.', ",");
    let day = module_sdk_ledger::kernel::format_date_ua(start);
    match (rule, quarantine) {
        (_, true) => Ok(IsolationPay::Percent {
            percent,
            source,
            warning: None,
        }),
        (IsolationRule::QuarantineOnly, false) => Ok(IsolationPay::NoQuarantine {
            warning: format!(
                "З {} допомога за самоізоляцію, обсервацію в розмірі {pct} % середньої заробітної плати незалежно від стажу виплачується лише на період карантину, встановленого Кабінетом Міністрів України (ч. 2 ст. 17 Закону № 1105-XIV у ред. {}); на {day} карантину немає — відсоток за страховим стажем. Перевірте причину в ЕЛН",
                module_sdk_ledger::kernel::format_date_ua(rule_v.valid_from),
                rule_v.act,
            ),
        }),
        (
            IsolationRule::CovidAll | IsolationRule::CovidMedics | IsolationRule::CovidMedicsRehab,
            false,
        ) => {
            let ended = KMU_QUARANTINE
                .versions(ctx)?
                .into_iter()
                .filter_map(|v| v.valid_to)
                .filter(|to| *to < start)
                .max();
            let lead = match ended {
                Some(to) => format!(
                    "Карантин COVID-19 відмінено з 24:00 {}",
                    module_sdk_ledger::kernel::format_date_ua(to)
                ),
                None => {
                    format!("Карантину, встановленого Кабінетом Міністрів України, на {day} немає")
                }
            };
            Ok(IsolationPay::Percent {
                percent,
                source,
                warning: Some(format!(
                    "{lead}. Допомогу за самоізоляцію, обсервацію розраховано в розмірі {pct} % середньої заробітної плати незалежно від стажу (ч. 2 ст. 17 Закону № 1105-XIV у ред. {}, без умови карантину); перевірте причину в ЕЛН",
                    rule_v.act
                )),
            })
        }
    }
}

/// Causes of temporary disability. A maternity leave is a separate document
/// (`payroll.maternity_leave`).
pub const SICK_CAUSES: &[(&str, &str)] = SickCause::OPTIONS;

/// The header of «Тимчасова непрацездатність».
#[derive(DocFields, Debug, Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent yes/no fields of the header of a sick leave (checkboxes of the form and of the claim to the Pension Fund), read by name"
)]
pub struct SickLeaveHeader {
    #[field(party(role = EMPLOYEE),
        label = "Працівник",
        choice(crate::hr::works_on(
            Self::F.start_date.name(),
            "на дату початку непрацездатності"
        ))
    )]
    pub employee: Ref<Employee>,
    #[field(label = "Номер листка непрацездатності (ЕЛН)")]
    pub certificate: Option<String>,
    /// For the register of ЕЛН (`hr.sick_register`). Entered by hand; the sums do not depend on it
    /// (ст. 23, 26 Закону № 1105-XIV).
    #[field(label = "ЕЛН сформовано")]
    pub eln_formed_on: Option<NaiveDate>,
    /// Порядок № 28-1, дод. 1, розд. I, графа 9: «первинний (1), продовження (2)».
    #[field(
        label = "Продовження листка непрацездатності",
        default_value(json!(false)),
        hint = "Графа 9 заяви-розрахунку до ПФУ: первинний листок — 1, продовження — 2"
    )]
    pub continuation: bool,
    /// П. 25 Порядку № 1266: the base period of the case is that of its primary leave. Read only
    /// when the leaves before this continuation are not in the program
    /// ([`crate::payroll::calc::sick::OutsideCase`]).
    #[field(
        label = "Середньоденна за первинним листком",
        visible_when(Condition::field_in(Self::F.continuation, &["true"])),
        hint = "Лише коли попереднього листка випадку немає в програмі (його оплачено в іншій програмі): середньоденна, з якої нараховано первинний листок, з усіма знаками. Розрахунковий період випадку — перед місяцем первинного листка (п. 25 Порядку № 1266)"
    )]
    pub case_avg_daily: Option<Exact>,
    /// Ч. 2, 3, 4 ст. 15 Закону № 1105-XIV: the employer's first days and the limits of a care are
    /// counted for the case.
    #[field(
        label = "Уже оплачено днів за попередніми листками",
        visible_when(Condition::field_in(Self::F.continuation, &["true"])),
        hint = "Лише коли попереднього листка випадку немає в програмі: скільки календарних днів випадку вже оплачено. На них зменшуються перші дні коштом роботодавця, а для догляду — межа днів допомоги (дні стаціонару з дитиною не рахуйте) (ст. 15 Закону № 1105-XIV)"
    )]
    pub case_paid_days: Option<i64>,
    #[field(
        label = "Причина непрацездатності",
        default_value(json!(SickCause::Illness.code()))
    )]
    pub cause: Option<SickCause>,
    // The conditions stand before the dates: the form shows the groups in the order of their first
    // fields, and the percent and the days depend on the conditions.
    /// The full benefit of a self-isolation regardless of the tenure ([`isolation_pay`]).
    #[field(
        label = "Самоізоляція: медичний працівник або фахівець з реабілітації",
        hint = "Лише для причини «Самоізоляція, обсервація»: медичним працівникам (з 19.05.2020) і фахівцям з реабілітації (з 01.01.2023) — 100 % середньої незалежно від стажу, решті — 50 % (ч. 2 ст. 17 Закону № 1105-XIV)"
    )]
    pub isolation_profession: Option<IsolationProfession>,
    /// Абз. 2 ч. 3 ст. 15 Закону № 1105-XIV: care of a sick child under 14 in an in-patient
    /// hospital is paid for the whole stay, not for at most 14 days
    /// ([`rates::sick_benefit_days_limit`]).
    #[field(
        label = "Дитина на стаціонарному лікуванні",
        default_value(json!(false)),
        hint = "Лише для причини «Догляд за хворою дитиною до 14 років»: особа перебуває в стаціонарі разом з дитиною — допомога за весь час (абз. 2 ч. 3 ст. 15 Закону № 1105-XIV). Без позначки — не більш як за 14 календарних днів"
    )]
    pub child_inpatient: bool,
    /// П. 2 ч. 1 ст. 30 Закону № 796-XII: care of a sick child under 14 affected by the Chornobyl
    /// catastrophe is paid at 100 % regardless of the tenure «за весь період хвороби».
    #[field(
        label = "Дитина, постраждала внаслідок Чорнобильської катастрофи",
        default_value(json!(false)),
        hint = "Лише для причини «Догляд за хворою дитиною до 14 років»: допомога — 100 % середньої незалежно від страхового стажу за весь період хвороби, без межі 14 календарних днів (п. 2 ч. 1 ст. 30 Закону № 796-XII)"
    )]
    pub child_chernobyl: bool,
    /// Ч. 4 ст. 15 Закону № 1105-XIV: in an exceptional case, care of a sick family member is paid
    /// for at most 7 days, not 3.
    #[field(
        label = "Винятковий випадок догляду (до 7 днів)",
        default_value(json!(false)),
        hint = "Лише для причини «Догляд за хворим членом сім'ї»: з урахуванням тяжкості хвороби члена сім'ї та побутових обставин допомога — не більш як за 7 календарних днів, інакше — за 3 (ч. 4 ст. 15 Закону № 1105-XIV)"
    )]
    pub care_exceptional: bool,
    #[field(label = "Дата початку", derived(crate::documents::follow::DOCUMENT_DATE_RULE, &["date"]))]
    pub start_date: NaiveDate,
    #[field(label = "Дата закінчення", key)]
    pub end_date: NaiveDate,
    #[field(
        label = "Відсоток оплати за стажем",
        hint = "Типово — з картки працівника; коли там порожньо — за страховим стажем, унесеним у картку фізичної особи. Незалежно від стажу 100 % — працівникам резидента Дія Сіті й пільговим категоріям (п. 5, 6 ч. 1 ст. 17 Закону № 1105-XIV)",
        derived(
            "payroll.sickPercent",
            &["employee", "cause", "childChernobyl", "isolationProfession", "startDate"]
        )
    )]
    pub percent: Option<SickPercent>,
    /// Ч. 4 ст. 12, ч. 2 ст. 14 Закону № 1105-XIV: the tenure is taken from the register of
    /// insured persons, never from the months kept in this program.
    #[field(
        label = "Страховий стаж менше 6 місяців за останні 12 місяців",
        default_value(json!(false)),
        hint = "Позначте лише за даними реєстру застрахованих осіб (ПФУ): програма страховий стаж не визначає. Середньоденна тоді обмежується мінімальною зарплатою / 30,44 (ч. 4 ст. 12 Закону № 1105-XIV)"
    )]
    pub short_tenure: bool,
    /// Порядок № 28-1, дод. 1, розд. I, графи 21, 22: «Страховий стаж (у повних місяцях):
    /// загальний; за останні 12 місяців», taken from the register of insured persons.
    #[field(
        label = "Страховий стаж, повних місяців",
        hint = "Загальний страховий стаж за реєстром застрахованих осіб (ПФУ): графа 21 заяви-розрахунку"
    )]
    pub tenure_months: Option<i64>,
    #[field(
        label = "Стаж за останні 12 місяців, повних місяців",
        hint = "За реєстром застрахованих осіб: графа 22 заяви-розрахунку; менше 6 — позначте «Страховий стаж менше 6 місяців»"
    )]
    pub tenure_months12: Option<i64>,
    #[field(
        label = "Календарних днів",
        read_only,
        computed,
        hint = "Рахується з дат початку й закінчення, обидва дні включно"
    )]
    pub total_days: Option<DayCount>,
    #[field(
        label = "Днів за рахунок роботодавця",
        read_only,
        computed,
        hint = "Визначається за причиною непрацездатності: перші дні, які оплачує роботодавець (абз. 2 ч. 2 ст. 15 Закону № 1105-XIV)"
    )]
    pub employer_days: Option<DayCount>,
    #[field(
        label = "Днів за рахунок ПФУ",
        read_only,
        computed,
        hint = "Рахується: календарні дні мінус дні за рахунок роботодавця"
    )]
    pub pfu_days: Option<DayCount>,
    #[field(
        label = "Днів без оплати",
        read_only,
        computed,
        hint = "Дні догляду понад межу закону: за хворою дитиною — понад 14 календарних днів (без стаціонару), за хворим членом сім'ї — понад 3 (у винятковому випадку — 7); допомогу за них не нараховують (ч. 3, 4 ст. 15 Закону № 1105-XIV)"
    )]
    pub benefit_unpaid_days: Option<DayCount>,
    /// How much the monthly cap (ч. 3 ст. 17 Закону № 1105-XIV) cut from the Pension Fund benefit
    /// only because the employer's first days count towards it. Feeds the warning of
    /// [`month_cap_employer_warning`].
    #[field(
        label = "Допомогу ПФУ зменшено через дні роботодавця",
        hidden,
        read_only,
        computed
    )]
    pub month_cap_employer_cut: Option<Amount>,
    /// Until 31.12.2022: the benefit for seasonal or temporary work is cut by the limit of 75 days
    /// a year (абз. 4 ч. 2 ст. 22 Закону № 1105-XIV). Feeds the warning of
    /// [`care_days_limit_warning`].
    #[field(
        label = "Допомогу обмежено річною межею сезонних і тимчасових робіт",
        hidden,
        read_only,
        computed
    )]
    pub seasonal_year_limit: Option<bool>,
    #[field(
        label = "Середньоденна заробітна плата",
        read_only,
        hint = "Рахується із заробітку за 12 місяців перед місяцем непрацездатності (Порядок № 1266)"
    )]
    pub avg_daily: Option<Amount>,
    #[field(
        label = "Сума за рахунок роботодавця",
        read_only,
        hint = "Рахується: середньоденна × дні за рахунок роботодавця × відсоток оплати за стажем"
    )]
    pub employer_amount: Option<Amount>,
    #[field(
        label = "Сума за рахунок ПФУ",
        read_only,
        hint = "Рахується: середньоденна × дні за рахунок ПФУ × відсоток оплати за стажем"
    )]
    pub pfu_amount: Option<Amount>,
    #[field(
        label = "Розрахунок",
        ctor = text,
        read_only,
        computed,
        hint = "Заповнюється під час розрахунку документа: формули, середній заробіток і розрахунковий період"
    )]
    pub calculation: Option<String>,
    /// Порядок фінансування страхувальників (постанова правління ПФУ від 19.08.2025 № 28-1,
    /// z1476-25). Under п. 4 the заява-розрахунок is due «не пізніше 5 робочих днів з дати
    /// прийняття рішення страхувальником про призначення страхової виплати»; under п. 11 the notice
    /// of the payment is due «не пізніше 30 календарних днів з дати зарахування страхових коштів на
    /// окремий рахунок».
    #[field(
        label = "Дата рішення про призначення допомоги",
        hint = "Рішення комісії із соцстрахування (уповноваженого). Лікарняні (крім переведення на легшу роботу) нараховує зарплата місяця рішення; поки дати немає — місяця, у якому листок закрито. Заява-розрахунок до ПФУ — не пізніше 5 робочих днів після нього (п. 4 Порядку № 28-1). Саме рішення — не пізніше 10 робочих днів з дня, коли листок вважається виданим: через 7 днів після закриття (ч. 1 ст. 24 Закону № 1105-XIV, наказ МОЗ № 1234)"
    )]
    pub commission_date: Option<NaiveDate>,
    #[field(label = "Заяву-розрахунок подано до ПФУ")]
    pub claim_date: Option<NaiveDate>,
    #[field(label = "Номер (квитанція) заяви-розрахунку")]
    pub claim_ref: Option<String>,
    #[field(
        label = "Кошти ПФУ зараховано на окремий рахунок",
        hint = "Повідомлення про виплату — не пізніше 30 календарних днів після зарахування (п. 11 Порядку № 28-1)"
    )]
    pub funds_date: Option<NaiveDate>,
    #[field(label = "Повідомлення про виплату подано")]
    pub payment_notice_date: Option<NaiveDate>,
    /// Stamp of the fill calculation: fingerprints of the base it read, and its warnings
    /// ([`crate::domain::average_stamp`]). Not a field of the form.
    #[field(no_meta)]
    pub average_stamp: Option<String>,
}

/// The totals: the sick pay of both payers.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct SickLeaveTotals {
    #[field(no_meta, default)]
    pub total: Amount,
}

fn employer_days_after_dismissal_warning(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    start: NaiveDate,
) -> Result<Option<Notice>> {
    let cause = cause_code(doc)?;
    let end = doc.header.read(SickLeaveHeader::F.end_date);
    let (Some(emp), Ok(Some(end))) = (load_employee_opt(ctx, doc)?, end) else {
        return Ok(None);
    };
    if !paid_after_dismissal(&cause) || end < start {
        return Ok(None);
    }
    // The employer's days that the leave calculation gave (for a continuation, only those its case
    // had left).
    let employer = day_count(doc, SickLeaveHeader::F.employer_days)?;
    if employer == 0 {
        return Ok(None);
    }
    let employer_to = dates::add_days(start, employer - 1).min(end);
    let tl = Timeline::load(ctx, &doc.org, &emp)?;
    if !tl.is_employed_on(start) || tl.employed_throughout(start, employer_to) {
        return Ok(None);
    }
    Ok(Some(Notice::on(
        N::SickEmployerDaysAfterDismissal,
        FieldError::new(
            SickLeaveHeader::F.employer_days.name(),
            "Частина перших днів коштом роботодавця припадає на час після звільнення: програма оплачує їх роботодавцем, бо право на допомогу виникло в період роботи (ч. 1 ст. 12 Закону № 1105-XIV); Порядок № 440 цього випадку не врегульовує (норму ще звіряємо)",
        ),
    )))
}

/// The causes of ч. 2 ст. 15 Закону № 1105-XIV whose benefit is paid «за весь період до відновлення
/// працездатності … незалежно від звільнення»: п. 1 (an illness or an injury not related to an
/// accident at work) and п. 7 (self-isolation, observation) of ч. 1 ст. 15. The right arises from
/// an insured event during employment, the day of dismissal included (ст. 12 ч. 1 абз. 2), and the
/// employer of the main place of work assigns and pays the benefit at the expense of the Pension
/// Fund (ст. 22 ч. 1, 3; ст. 26).
pub const PAID_AFTER_DISMISSAL: &[&str] = &["ILLNESS", "INJURY", "QUARANTINE"];

/// Whether a sick leave with this cause is still paid after dismissal ([`PAID_AFTER_DISMISSAL`]).
pub fn paid_after_dismissal(cause: &str) -> bool {
    PAID_AFTER_DISMISSAL.contains(&cause)
}

/// The fill of the form ([`DocumentType::fill`]) and the computation the check of a document paid
/// by an average repeats (`average_check`, `payroll.average_up_to_date`): one body over the
/// bounded reads.
pub(crate) fn compute(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &mut Document) -> Result<()> {
    let f = SickLeaveHeader::F;
    let h = &mut doc.header;
    h.unset(f.total_days);
    h.unset(f.employer_days);
    h.unset(f.pfu_days);
    h.unset(f.benefit_unpaid_days);
    h.unset(f.seasonal_year_limit);
    h.unset(f.month_cap_employer_cut);
    h.unset(f.avg_daily);
    h.unset(f.employer_amount);
    h.unset(f.pfu_amount);
    h.unset(f.calculation);
    // Empty, not absent: a document holds every table of its type. The fill of a lighter work writes
    // the months.
    doc.tables.insert(
        SickLeaveTables::F.lighter_work.name().to_string(),
        Vec::new(),
    );
    match preview::preview_warned(ctx, doc)? {
        Some((p, warnings, based)) => {
            doc.header.write(f.avg_daily, p.daily);
            doc.header.write(f.calculation, p.note);
            // The last write: the stamp is of the document filled.
            average_stamp::put(
                doc,
                based.prints,
                CalcWarnings {
                    base: based.warnings,
                    sums: pfu_notices(ctx, &warnings)?
                        .into_iter()
                        .map(Notice::into_field_error)
                        .collect(),
                    refusal: based.refusal,
                },
            )?;
        }
        None => average_stamp::clear(doc),
    }
    Ok(())
}

/// What the calculation stamp keeps of the average of a sick leave: the fingerprint of its base and
/// the warnings about its gaps ([`base_warnings`]).
struct Based {
    prints: Vec<serde_json::Value>,
    warnings: Vec<FieldError>,
    refusal: Option<FieldError>,
}

/// Why the sick leave is not posted: a month of its base is worked but not accrued yet. With less
/// than a calendar month of employment it is posted, without the benefit.
fn refusal(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    result: &AverageResult,
    hired: Option<NaiveDate>,
    date: NaiveDate,
) -> Result<Option<FieldError>> {
    if hired.is_some() {
        return Ok(None);
    }
    Ok(unaccrued_base_error(ctx, date, result, false)?
        .map(|text| FieldError::new(SickLeaveHeader::F.avg_daily.name(), text)))
}

/// The warnings on `avgDaily` about the gaps in the base period of the average of a sick leave. The
/// open document and the stamp of its fill report the same ones.
fn base_warnings(result: &AverageResult) -> Vec<FieldError> {
    result.gap_warnings(SickLeaveHeader::F.avg_daily.name())
}

/// Why the sums of the leave are zero: less than a calendar month of employment before the case
/// ([`under_a_month_text`]). It reads the personnel history only, so the form gives it too, and it
/// comes before every other warning of the document: they are about sums it does not have.
fn under_a_month_notice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    emp: Option<&crate::hr::Employee>,
    start: NaiveDate,
) -> Result<Option<Notice>> {
    let Some(emp) = emp else {
        return Ok(None);
    };
    let case = sick_case_of(ctx, doc, &emp.id, (start, &cause_code(doc)?))?;
    let timeline = Timeline::load(ctx, &doc.org, emp)?;
    let Some(hired) = case.hired_under_a_month(&timeline) else {
        return Ok(None);
    };
    Ok(Some(Notice::on(
        PayrollNotice::EmployedUnderAMonth,
        FieldError::new(
            SickLeaveHeader::F.avg_daily.name(),
            under_a_month_text(ctx, hired, case.start, doc.date, false)?,
        ),
    )))
}

/// Whether the sums of a sick leave are determined outside the program: the document has none, and
/// the accountant enters them as a row of «Нарахування зарплати» ([`under_a_month_notice`]).
pub(crate) fn sums_entered_by_hand(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    emp: &crate::hr::Employee,
    start: NaiveDate,
) -> Result<bool> {
    Ok(under_a_month_notice(ctx, doc, Some(emp), start)?.is_some())
}

/// The warnings on `pfuAmount` about the sum at the expense of the Pension Fund, as the explanation
/// gives them: the catalogue notices for their reasons.
fn pfu_notices(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    warnings: &[Reason],
) -> Result<Vec<Notice>> {
    let rule = ctx.app().calc_rule(rule::SICK_PAY);
    warnings
        .iter()
        .map(|w| {
            Ok(Notice::on(
                PayrollNotice::of_benefit_reason(w.code())?,
                FieldError::new(
                    SickLeaveHeader::F.pfu_amount.name(),
                    text::reason_text(w, rule),
                ),
            ))
        })
        .collect()
}

impl DocumentType for SickLeaveType {
    fn meta(&self) -> DocumentTypeMeta {
        let f = SickLeaveHeader::F;
        DocumentTypeMeta::of(
            doc_types::SICK_LEAVE,
            "Тимчасова непрацездатність",
            "Тимчасова непрацездатність",
        )
        .total_labels(&[total_labels::TOTAL])
        .number_prefix("ЛН-")
        .printable()
        .header_of::<SickLeaveHeader>()
        .tables_of::<SickLeaveTables>()
        // Field groups. The employee and the cause are the sick leave itself and stay outside them;
        // the claim to ПФУ is filed after the payment, so its group comes last.
        .facet(
            "Підстава",
            &[
                f.certificate.name(),
                f.eln_formed_on.name(),
                f.continuation.name(),
                f.case_avg_daily.name(),
                f.case_paid_days.name(),
            ],
        )
        .facet(
            "Умови",
            &[
                f.isolation_profession.name(),
                f.child_inpatient.name(),
                f.child_chernobyl.name(),
                f.care_exceptional.name(),
            ],
        )
        .facet(
            "Строки",
            &[
                f.start_date.name(),
                f.end_date.name(),
                f.total_days.name(),
                f.employer_days.name(),
                f.pfu_days.name(),
                f.benefit_unpaid_days.name(),
            ],
        )
        .facet(
            "Сума",
            &[
                f.percent.name(),
                f.tenure_months.name(),
                f.tenure_months12.name(),
                f.short_tenure.name(),
                f.avg_daily.name(),
                f.employer_amount.name(),
                f.pfu_amount.name(),
                f.calculation.name(),
            ],
        )
        .facet(
            "Заява до ПФУ",
            &[
                f.commission_date.name(),
                f.claim_date.name(),
                f.claim_ref.name(),
                f.funds_date.name(),
                f.payment_notice_date.name(),
            ],
        )
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        compute(ctx, doc)
    }

    /// The table of the months of a lighter work is shown only for that cause.
    fn view(
        &self,
        _ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        out: &mut DocView,
    ) -> Result<()> {
        if !lighter::is_lighter(doc)? {
            out.state(
                SickLeaveTables::F.lighter_work.name(),
                FieldState {
                    visible: Some(false),
                    ..FieldState::default()
                },
            );
        }
        Ok(())
    }

    /// Warnings about the leave itself (bounded reads); [`Self::check_books`] checks the average
    /// and the other documents.
    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        let f = SickLeaveHeader::F;
        let Some(start) = doc.header.read(f.start_date)? else {
            return Ok(());
        };
        let emp = load_employee_opt(ctx, doc)?;
        out.notices(under_a_month_notice(ctx, doc, emp.as_ref(), start)?);
        out.notices(short_tenure_warning(doc)?);
        out.notices(employer_days_after_dismissal_warning(ctx, doc, start)?);
        out.notices(care_days_limit_warning(ctx, doc, start)?);
        out.notices(month_cap_employer_warning(doc)?);
        out.notices(outside_case_warnings(ctx, doc, start)?);
        if let Some(end) = doc.header.read(f.end_date)? {
            let decided = doc.header.read(f.commission_date)?;
            out.notices(assignment_late_warning(ctx, (end, decided), false)?);
        }

        let profession = doc.header.read(f.isolation_profession)?;
        out.notices(tenure_percent_notice(ctx, doc, emp.as_ref(), start)?);
        match isolation_pay(ctx, emp.as_ref(), start, &cause_code(doc)?, profession)? {
            IsolationPay::Percent {
                warning: Some(w), ..
            } => {
                out.notice(Notice::on(
                    N::SickIsolationWithoutQuarantine,
                    FieldError::new(f.cause.name(), w),
                ));
            }
            IsolationPay::NoQuarantine { warning: w } => {
                out.notice(Notice::on(
                    N::SickIsolationTenurePercent,
                    FieldError::new(f.cause.name(), w),
                ));
            }
            IsolationPay::Percent { warning: None, .. } | IsolationPay::Tenure => {}
        }
        Ok(())
    }

    /// The average reads the accruals of the base period (other documents), so these checks belong
    /// to posting, not to the form. Before the write: the leave is not posted until the base period
    /// is accrued; with less than a calendar month of employment it is posted without the benefit
    /// (the absence is kept) rather than rejected. After the write, for a user's posting: the gaps
    /// of the base, the sum at the expense of the Pension Fund and «Розрахунок застарів». While the
    /// stamp of the fill stands, it gives these without reading the base again ([`average_stamp`]).
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Commit {
            return Ok(());
        }
        let f = SickLeaveHeader::F;
        let Some(start) = doc.header.read(f.start_date)? else {
            return Ok(());
        };
        let short_tenure = doc.header.read(f.short_tenure)?.is_some_and(|b| b);
        let stamped = average_stamp::stamped(doc, |p| stamp_stands(ctx, doc, p))?;
        if !out.shows_warnings() {
            let refused = match stamped {
                Some(w) => w.refusal,
                None => {
                    let Some(emp) = load_employee_opt(ctx, doc)? else {
                        return Ok(());
                    };
                    // The base period of the case (for a continuation, that of its primary leave).
                    let case = sick_case_of(ctx, doc, &emp.id, (start, &cause_code(doc)?))?;
                    let (result, hired) = preview_inputs(ctx, doc, &emp, |i| {
                        Ok((
                            case.average(ctx, i, short_tenure)?,
                            case.hired_under_a_month(i.timeline),
                        ))
                    })?;
                    refusal(ctx, &result, hired, doc.date)?
                }
            };
            if let Some(e) = refused {
                out.error(e);
            }
            return Ok(());
        }
        out.notices(benefit_month::document_notices(ctx, doc)?);
        // While the stamp of the fill stands, its warnings are shown as catalogue notices.
        match stamped.and_then(|w| PayrollNotice::of_messages(&[w.base, w.sums].concat())) {
            // A stamp of an earlier version also keeps the warning that the form gives itself.
            Some(notices) => {
                let own = PayrollNotice::EmployedUnderAMonth;
                out.notices(notices.into_iter().filter(|n| n.code() != own.code()));
            }
            None => {
                // The base period of the case (for a continuation, that of its primary leave).
                if let Some(emp) = load_employee_opt(ctx, doc)? {
                    let case = sick_case_of(ctx, doc, &emp.id, (start, &cause_code(doc)?))?;
                    out.notices(crate::payroll::PayrollNotice::kept(average_gap_warning(
                        ctx,
                        doc,
                        f.avg_daily.name(),
                        |i| Ok(base_warnings(&case.average(ctx, i, short_tenure)?)),
                    )?)?);
                }
                out.notices(pfu_warnings(ctx, doc)?);
            }
        }
        Ok(())
    }

    /// No movements: the monthly payroll accrues the sick pay
    /// ([`crate::payroll::calc::sick::accrual_month`]), with Дт 92… Кт 663 for the employer's days and Дт 378 Кт 663 for the rest, at the
    /// expense of the Pension Fund (ч. 1 і 3 ст. 22, ст. 26 Закону № 1105-XIV). `pfuAmount` is also
    /// the sum of the заява-розрахунок to the Fund.
    fn post(&self, _ctx: &PostingCtx<'_>, _doc: &Document) -> Result<MovementSet> {
        Ok(MovementSet::new())
    }
}

/// The cases paid 100 % regardless of the tenure by the cause itself: an accident at work and an
/// occupational disease (абз. 3 ч. 3 ст. 36 Закону № 1105-XIV) and the care of a child affected by
/// the Chornobyl catastrophe (п. 2 ч. 1 ст. 30 Закону № 796-XII).
fn full_by_cause(doc: &Document) -> Result<bool> {
    let cause = cause_code(doc)?;
    Ok(
        SickCause::of_code(&cause).is_some_and(SickCause::is_work_injury)
            || (cause == SickCause::ChildCare.code()
                && mark(doc, SickLeaveHeader::F.child_chernobyl)?),
    )
}

/// The code of the rule that derives «Відсоток оплати за стажем» ([`derive_percent`]).
pub(crate) const PERCENT_RULE: &str = "payroll.sickPercent";

/// What the document says when no percent of the sick pay has a ground.
pub(crate) const PERCENT_NEEDED: &str =
    "Вкажіть відсоток оплати за страховим стажем (ст. 17 Закону № 1105-XIV)";

/// Whether the sick leave lacks the percent of the tenure its sums need: a self-isolation has the
/// percent of the law ([`isolation_pay`]); the calculation without earnings (or with less than a
/// month of employment) gives nothing at any percent.
fn percent_missing(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    let f = SickLeaveHeader::F;
    let h = &doc.header;
    if h.read(f.percent)?.is_some() || h.read(f.avg_daily)?.is_some_and(Amount::is_zero) {
        return Ok(false);
    }
    let Some(start) = h.read(f.start_date)? else {
        return Ok(false);
    };
    let emp = load_employee_opt(ctx, doc)?;
    if let Some(emp) = &emp
        && full_pay::full_pay(ctx, emp, start)?
    {
        return Ok(false);
    }
    let profession = h.read(f.isolation_profession)?;
    let pay = isolation_pay(ctx, emp.as_ref(), start, &cause_code(doc)?, profession)?;
    Ok(!matches!(pay, IsolationPay::Percent { .. }))
}

/// The notice of a percent below the full pay with a blank card: it is of the tenure entered, and
/// the categories of п. 5 ч. 1 ст. 17 Закону № 1105-XIV the base does not keep are paid in full.
fn tenure_percent_notice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    emp: Option<&crate::hr::Employee>,
    start: NaiveDate,
) -> Result<Option<Notice>> {
    let f = SickLeaveHeader::F.percent;
    let (Some(emp), Some(percent)) = (emp, doc.header.read(f)?) else {
        return Ok(None);
    };
    if emp.sick_percent.is_some()
        || percent == SickPercent::Full
        || full_pay::full_pay(ctx, emp, start)?
    {
        return Ok(None);
    }
    Ok(Some(Notice::on(
        N::SickPercentByTenure,
        f.error(format!(
            "{} % — за страховим стажем. Звірте стаж із реєстром застрахованих осіб. Пільговим категоріям (ветерани війни, члени сімей загиблих, постраждалі від Чорнобильської катастрофи 1–3 категорій, донори з правом на пільгу та ін.) належить 100 % незалежно від стажу (п. 5 ч. 1 ст. 17 Закону № 1105-XIV)",
            percent.code(),
        )),
    )))
}

/// Derives «Відсоток оплати за стажем». The first case that applies decides:
///
/// * a self-isolation that the law pays regardless of the tenure (ч. 2 ст. 17 Закону № 1105-XIV):
///   none, because the percentage by tenure is not asked for;
/// * a cause paid in full regardless of the tenure ([`full_by_cause`]): 100 %;
/// * an employee whose category the database knows ([`full_pay::full_pay`]: a specialist of a Дія
///   Сіті resident, a veteran, the Chornobyl catastrophe): 100 %, whatever the employee card says;
/// * the percentage from the employee card (a code of the same list);
/// * if that is blank, the percentage for the tenure entered in the person card
///   ([`offered_sick_percent`]), or nothing when the tenure is not known.
///
/// The percentage from the card is an offer: the tenure is that of the first day of the incapacity
/// (ч. 1 ст. 17), so a saved leave keeps the percentage it took even when the card changes.
pub(crate) fn derive_percent(
    ctx: &module_sdk_ledger::ReadCtx<'_>,
    scope: &module_sdk_ledger::meta::derived::DeriveScope<'_>,
) -> Result<Derived> {
    let f = SickLeaveHeader::F;
    let (Some(org), Some(date)) = (scope.org, scope.date) else {
        return Ok(Derived::Undecided);
    };
    let mut view = Document::new(scope.form, org, date);
    if let Some(id) = scope.id {
        view.id = id;
    }
    view.header = scope.header.clone();
    let reads: &dyn module_sdk_ledger::BoundedReads = ctx;
    // saturate(input): a blank or malformed date in a draft derives nothing; the field check
    // reports it
    let start = view.header.read(f.start_date).ok().flatten();
    let emp = load_employee_opt(reads, &view)?;
    if let Some(start) = start {
        // saturate(input): a malformed profession of a draft is none; the check of the field reports it
        let profession = view.header.read(f.isolation_profession).ok().flatten();
        if let IsolationPay::Percent { .. } =
            isolation_pay(reads, emp.as_ref(), start, &cause_code(&view)?, profession)?
        {
            return Ok(Derived::Value(serde_json::Value::Null));
        }
    }
    let value = |p: SickPercent| FieldValue::write_value(&p);
    if full_by_cause(&view)? {
        return Ok(Derived::Value(value(SickPercent::Full)));
    }
    let Some(emp) = emp else {
        return Ok(Derived::Undecided);
    };
    if let Some(start) = start
        && full_pay::full_pay(reads, &emp, start)?
    {
        return Ok(Derived::Offer(value(SickPercent::Full)));
    }
    let percent = match (emp.sick_percent, start) {
        (Some(p), _) => Some(p.value().normalize().to_string()),
        (None, Some(start)) => offered_sick_percent(ctx, &emp, start)?.map(|p| p.to_string()),
        (None, None) => None,
    };
    Ok(match percent.and_then(|p| SickPercent::parse(&p)) {
        Some(p) => Derived::Offer(value(p)),
        None => Derived::Undecided,
    })
}

/// The invariants of the sick leave (`module_sdk_ledger::typed::DocInvariants`): the absence
/// checked against the employment and the other absences, the insurance tenure, and the days after
/// dismissal. The shared checks (`check_absence` and [`check_tenure`]; the maternity leave has the
/// same tenure fields) read the document itself, with the start and end dates strictly.
impl DocInvariants for SickLeave {
    type Reading = DocDraft<SickLeave>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        check_absence(ctx, &doc.doc, errors, false)?;
        check_tenure(&doc.doc, errors)?;
        check_outside_case(&doc.header, errors);
        lighter::check(ctx, &doc.doc, errors)?;
        let f = SickLeaveHeader::F;
        if percent_missing(ctx, &doc.doc)? {
            errors.push(f.percent.error(PERCENT_NEEDED));
        }
        if let (Some(emp), Some(end)) = (load_employee_opt(ctx, &doc.doc)?, doc.header.end_date) {
            let tl = Timeline::load(ctx, &doc.doc.org, &emp)?;
            // A sick leave that began during employment and continues after dismissal is paid in
            // full for an illness, an injury or a self-isolation (ч. 2 ст. 15 Закону № 1105-XIV:
            // «незалежно від звільнення»). For other causes the law gives no such right, so the
            // days after dismissal are not paid.
            if let Some(start) = doc.header.start_date
                && tl.is_employed_on(start)
                && !tl.employed_throughout(start, end)
                && !paid_after_dismissal(&cause_code(&doc.doc)?)
            {
                errors.push(f.end_date.error(
                    "Лікарняний триває після звільнення, а дні після звільнення оплачуються лише при хворобі, травмі, самоізоляції чи обсервації (ч. 2 ст. 15 Закону № 1105-XIV, «незалежно від звільнення» — лише для п. 1 і 7 ч. 1 ст. 15). Вкажіть датою закінчення день звільнення",
                ));
            }
        }
        Ok(())
    }
}

/// Registers the document type and its print forms.
pub fn register(m: &mut ModuleBuilder<'_>) {
    // Registers the rule that derives the percentage by tenure.
    m.derive_rule(PERCENT_RULE, std::sync::Arc::new(derive_percent));
    m.document(SickLeaveType)
        .print(print::sick_leave_calc::SickLeaveCalc)
        .typed::<SickLeave>()
        .invariants()
        // Legally posted without records (a source document of the payroll calculation: the accrual
        // writes its records): `engine.posted_has_movements`.
        .legal_path("engine.posted_has_movements");
    m.contribute::<module_sdk_ledger::access::Grants>(SICK_LEAVE_TO_PAYROLL_ACCOUNTANT);
}

/// «Тимчасова непрацездатність» is in «Кадри», but the payroll accountant enters it, as in BAS: by
/// design, the role «Бухгалтер із зарплати» (`payroll_work` + `hr_view`) creates, posts and prints
/// it.
const SICK_LEAVE_TO_PAYROLL_ACCOUNTANT: module_sdk_ledger::access::Grant =
    module_sdk_ledger::access::Grant::into_role(
        module_sdk_ledger::access::roles::PAYROLL_ACCOUNTANT,
        &[module_sdk_ledger::access::Part::doc::<SickLeave>(
            module_sdk_ledger::access::Level::Work,
        )],
    );

/// Whether the fingerprints in the document's stamp still match the current data of its employee
/// ([`AverageInputs::stands`]; [`history_bound`] sets the history the document reads). A
/// continuation never uses its stamp, because its insured case (the base period, the employer's
/// days) comes from its primary leave, another document that the digest of this one does not cover.
fn stamp_stands(
    ctx: &dyn PostingReads,
    doc: &Document,
    prints: &[serde_json::Value],
) -> Result<bool> {
    if mark(doc, SickLeaveHeader::F.continuation)? {
        return Ok(false);
    }
    match doc.header.read(SickLeaveHeader::F.employee)? {
        Some(e) => AverageInputs::stands(
            ctx,
            &doc.org,
            e,
            history_bound(doc),
            Some(AnyDocRef(doc.id)),
            prints,
        ),
        None => Ok(false),
    }
}
