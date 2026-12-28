//! `payroll.pdfo_rate`, `payroll.military_levy_rate`, `payroll.esv_rate` (template Т5 «amount =
//! base × rate» per key, `RateTimesBase::per_key`): an employee's tax for a month is its base times
//! the rate of the legal norm in force in that month.
//!
//! Several documents write a month's taxes: the month's separate accrual documents (vacation pay,
//! the first half of the month) and the monthly payroll, which records the rest of the month's
//! bases and the month's tax minus what the others withheld; a later document corrects the ESV of
//! an earlier month of action. So the rule does not check a single movement but the sum in the
//! register `payroll.taxes` per (employee, tax, month of action) over every document:
//! `Σ amount = round(Σ base × rate)`. Each document rounds its own part, so the allowed difference
//! is half a kopeck per document of the key (at least a kopeck): once the monthly payroll is
//! posted, the sum is exact. The template sums the key; the module supplies the rate of a key, the
//! text and the figures.
//!
//! The rate is the parameter on the first day of the month of action (as the payroll takes it:
//! `Rates::of_month`): `pdfo_rate` (ПКУ п. 167.1, 18 %), `military_levy_rate` (пп. 1.3 п. 16¹
//! підрозд. 10 розд. XX ПКУ: 1,5 % до 30.11.2024, 5 % з 01.12.2024; the parameter carries both),
//! `esv_rate` / `payroll.esv_rate_disabled` (Закон № 2464-VI ст. 8 ч. 5 абз. 1, ч. 13: 22 %, 8,41 %
//! for a person with a disability). The PDFO and ESV rules do not check a specialist of a Дія Сіті
//! resident in a month of the preferential regime: the preferential PDFO (5 % within the limit, ПКУ
//! пп. 170.14¹.2) and the minimum contribution (ч. 14¹ ст. 8 Закону № 2464-VI) are not «base × one
//! rate»; `payroll.diia_city_conditions_monthly` covers that regime. Nor does the PDFO rule check a
//! month in which an act withheld the tax of a nonresident at the rate of a treaty (ПКУ п. 103.2):
//! the act itself is checked against its recomputation. The wages under a treaty are checked by the
//! rate of the person's card (`Rates::of_person`).
//!
//! A state rule of the integrity check (`In·Bug`): every document of the module rejects a tax that
//! differs from its recomputation, so a finding is a defect of the program or a parameter changed
//! after posting (then `payroll.taxes_up_to_date` stops the closing too). Its findings on every
//! accounting scenario and the 5 demo templates were triaged (run as `Warn` first).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use module_sdk_ledger::invariants::{
    KeyRateBreach, KeyRateOf, Rate, RateKey, RateTimesBase, RateTimesBaseByKey,
};
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::{Basis, CheckCtx, Cost, Finding, Gate, Level, Outcome};
use module_sdk_ledger::{RuleMeta, report::std_params};
use serde_json::json;

use crate::domain::text::fmt_amount;
use crate::hr::Employee;
use crate::hr::PersonInfo;
use crate::payroll::documents::gph_act::{GPH_ACT, GphActHeader};
use crate::payroll::model::income_feature::IncomeFeature;
use crate::payroll::model::rates::Rates;
use crate::payroll::registers::payroll_taxes::{TAXES, TaxMove, tax};
use crate::payroll::rules::SINCE;

/// The rate of a tax for an employee in a month of action; `None` if the key is not checked.
type RateFn = fn(&Rates, &RateSubject<'_>) -> Option<Percent>;

/// What the rate of a key depends on.
pub struct RateSubject<'a> {
    pub emp: &'a Employee,
    pub disabled: bool,
    /// The month applies the Дія Сіті preferential regime and the record is a specialist.
    pub diia: bool,
}

fn pdfo_rate(r: &Rates, s: &RateSubject<'_>) -> Option<Percent> {
    (!s.diia).then_some(r.pdfo_rate)
}

fn military_levy_rate(r: &Rates, _: &RateSubject<'_>) -> Option<Percent> {
    // The levy of a specialist of a Дія Сіті resident is 5 % too (п. 16¹ підрозд. 10 розд. XX).
    Some(r.military_levy_rate)
}

/// The fee of a performer with a disability is the matter of
/// [`crate::payroll::rules::fee_of_disabled`]: the closed months of the earlier versions keep the
/// contribution charged at 8,41 %.
fn esv_rate(r: &Rates, s: &RateSubject<'_>) -> Option<Percent> {
    let own_rule = s.disabled && s.emp.employment.is_contractor();
    (!s.diia && !own_rule).then_some(r.esv_percent_for(s.emp, s.disabled))
}

/// The rates of the months and the employees of one check, shared by the three rules.
#[derive(Default)]
struct Loaded {
    rates: HashMap<(Id, Period), Rates>,
    employees: HashMap<Id, Option<(Employee, PersonInfo)>>,
    /// By organization: the performers and the months of their acts under a treaty.
    treaties: HashMap<Id, HashSet<(Id, Period)>>,
}

/// The performers and the months of the acts whose PDFO is at the rate of a treaty.
fn acts_under_treaty(ctx: &ReadCtx<'_>, org: &Id) -> Result<HashSet<(Id, Period)>> {
    let f = GphActHeader::F;
    let acts = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![GPH_ACT.into()]),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ..Default::default()
    })?;
    let mut out = HashSet::new();
    for act in acts {
        if act.header.read(f.treaty_exemption)? != Some(true) {
            continue;
        }
        if let Some(performer) = act.header.read(f.employee)? {
            out.insert((performer.id(), Period::of(act.date)));
        }
    }
    Ok(out)
}

/// Whether the PDFO of the key is withheld at the rate of a treaty.
fn is_under_treaty(ctx: &CheckCtx<'_>, org: &Id, key: &RateKey) -> Result<bool> {
    let (Some(employee), Some(action)) = (key.id("employee")?, key.period) else {
        return Ok(false);
    };
    let loaded = ctx.shared_typed("payroll.tax_rates", || RefCell::new(Loaded::default()));
    let mut loaded = loaded.borrow_mut();
    if let std::collections::hash_map::Entry::Vacant(e) = loaded.treaties.entry(*org) {
        e.insert(acts_under_treaty(&ctx.read, org)?);
    }
    Ok(loaded.treaties[org].contains(&(employee, action)))
}

/// Gets the rate of a key (employee, tax, month of action) with `f`.
fn key_rate(ctx: &CheckCtx<'_>, org: &Id, key: &RateKey, f: RateFn) -> Result<Option<Rate>> {
    let (Some(employee), Some(action)) = (key.id("employee")?, key.period) else {
        return Ok(None);
    };
    let loaded = ctx.shared_typed("payroll.tax_rates", || RefCell::new(Loaded::default()));
    let mut loaded = loaded.borrow_mut();
    if let std::collections::hash_map::Entry::Vacant(e) = loaded.rates.entry((*org, action)) {
        e.insert(Rates::of_month(&ctx.read, org, action)?);
    }
    if let std::collections::hash_map::Entry::Vacant(e) = loaded.employees.entry(employee) {
        let emp = ctx
            .read
            .catalog_item_opt(&employee)?
            .map(|_| Employee::load(&ctx.read, &employee))
            .transpose()?;
        let with_person = match emp {
            Some(emp) => {
                let person = PersonInfo::of(&ctx.read, &emp)?;
                Some((emp, person))
            }
            None => None,
        };
        e.insert(with_person);
    }
    let r = &loaded.rates[&(*org, action)];
    let Some((emp, person)) = &loaded.employees[&employee] else {
        return Ok(None);
    };
    let subject = RateSubject {
        emp,
        disabled: person.disabled_on(emp, action.last_day()),
        diia: r.diia_pdfo_rate.is_some() && crate::payroll::queries::diia::is_specialist(emp),
    };
    // A nonresident by his card: the rate of a treaty, as the payroll takes it.
    let r = r.of_person(&ctx.read, emp, action)?;
    // The template of the rule compares the fractions of the register (0.18, 0.015).
    Ok(f(&r, &subject).map(|rate| Rate {
        code: key
            .dim(TaxMove::F.tax.name())
            // saturate: the tax of the register key: a key without one names no tax (empty code)
            .unwrap_or_default()
            .to_string(),
        value: Exact::new(rate.fraction()),
    }))
}

fn pdfo_key(ctx: &CheckCtx<'_>, org: &Id, key: &RateKey) -> Result<Option<Rate>> {
    if is_under_treaty(ctx, org, key)? {
        return Ok(None);
    }
    key_rate(ctx, org, key, pdfo_rate)
}

/// The rate of a PDFO part by income feature (`payroll.df4_code_rate`), only for a feature with one
/// rate, that is, every feature but the wages (101 takes what is left of the month's tax: the
/// social benefit and the rounding of the other parts). For a specialist of a Дія Сіті resident it
/// is 18 % for the features outside the preferential income (not 102: the gig fee is 5 %). The fee
/// and the royalty of an act may be taxed at the rate of a treaty.
fn df4_code_key(ctx: &CheckCtx<'_>, org: &Id, key: &RateKey) -> Result<Option<Rate>> {
    let Some(feature) = key
        .dim(TaxMove::F.income_feature.name())
        .and_then(IncomeFeature::parse)
    else {
        return Ok(None);
    };
    if feature.is_wages() {
        return Ok(None);
    }
    let civil = feature == IncomeFeature::CIVIL_FEE;
    let of_act = civil || feature == IncomeFeature::ROYALTY;
    if of_act && is_under_treaty(ctx, org, key)? {
        return Ok(None);
    }
    key_rate(
        ctx,
        org,
        key,
        if civil { pdfo_rate } else { general_pdfo_rate },
    )
}

/// The general PDFO rate, the Дія Сіті regime included (the income outside the preferential one).
fn general_pdfo_rate(r: &Rates, _: &RateSubject<'_>) -> Option<Percent> {
    Some(r.pdfo_rate)
}

fn military_levy_key(ctx: &CheckCtx<'_>, org: &Id, key: &RateKey) -> Result<Option<Rate>> {
    key_rate(ctx, org, key, military_levy_rate)
}

fn esv_key(ctx: &CheckCtx<'_>, org: &Id, key: &RateKey) -> Result<Option<Rate>> {
    key_rate(ctx, org, key, esv_rate)
}

/// A tax's name as the texts show it («ПДФО»).
fn tax_name(code: &str) -> &'static str {
    match code {
        tax::PDFO => "ПДФО",
        tax::MILITARY_LEVY => "Військовий збір",
        tax::ESV => "ЄСВ",
        _ => "",
    }
}

fn message(b: &KeyRateBreach<'_>) -> String {
    let percent = (b.rate.value.decimal() * Decimal::ONE_HUNDRED).normalize();
    format!(
        "{}: {} за {} — {} грн, а база {} грн × {}% = {} грн (різниця {})",
        // saturate: the person's name in the message is empty if the breach has none
        b.names.first().cloned().unwrap_or_default(),
        // saturate: the tax in the message: a key without one shows empty
        tax_name(b.key.dim(TaxMove::F.tax.name()).unwrap_or_default()),
        // saturate: the month in the message: a key without one shows empty
        b.key.period.map(|p| p.label_ua()).unwrap_or_default(),
        fmt_amount(b.amount),
        fmt_amount(b.base),
        percent.to_string().replace('.', ","),
        fmt_amount(b.expected),
        fmt_amount(b.difference),
    )
}

/// Adds the key `{employee, tax, month}`, the fix, the link and the figures to the finding.
fn finish(f: Finding, b: &KeyRateBreach<'_>) -> Finding {
    let employee = b
        .key
        .dim(TaxMove::F.employee.name())
        // saturate: the employee from the finding's key: a key without one gives an empty value
        .unwrap_or_default()
        .to_string();
    let tax = b
        .key
        .dim(TaxMove::F.tax.name())
        // saturate: the tax from the finding's key: a key without one gives an empty value
        .unwrap_or_default()
        .to_string();
    let Some(action) = b.key.period else {
        return f;
    };
    f.key(json!({"employee": employee, "tax": tax, "month": action}))
        .fix(format!(
            "Перерахуйте й проведіть повторно нарахування зарплати за {}",
            action.label_ua()
        ))
        .link(Link::Report {
            code: "payroll.sheet".into(),
            params: std_params(&b.org, action.first_day(), action.last_day(), json!({})),
        })
        .details(json!({
            "register": TAXES,
            "employee": employee,
            "tax": tax,
            "month": action,
            "rate": b.rate.value,
            "base": b.base,
            "amount": b.amount,
            "expected": b.expected,
            "difference": b.difference,
            "documents": b.documents,
        }))
}

fn common_meta(m: RuleMeta) -> RuleMeta {
    m.area("payroll")
        .level(Level::L3)
        // Only the integrity check: a document of the module rejects a tax that differs from its
        // recomputation (a finding is a defect of the program or a parameter changed after
        // posting); the findings on every accounting scenario and the 5 demo templates were
        // triaged.
        .gate(Gate::Integrity)
        .outcome(Outcome::Bug)
        .since(SINCE)
        .cost(Cost::PerOrgPeriod)
}

/// A tax of `payroll.taxes` per (employee, tax, month of action).
const fn tax_rule(
    code: &'static str,
    label: &'static str,
    norm: &'static str,
    when: &'static [(&'static str, &'static str)],
    rate: fn(&CheckCtx<'_>, &Id, &RateKey) -> Result<Option<Rate>>,
) -> RateTimesBaseByKey {
    RateTimesBase::per_key(code, label, norm, TAXES, "base", "amount", KeyRateOf::Custom(rate))
        .key(&["employee", "tax", "actionPeriod"])
        .period_dim("actionPeriod")
        .when(when)
        .message(message)
        .cause("Податок записано за ставкою, що відрізняється від норми законодавства на місяць: норму змінено після проведення або документ розраховано помилково")
        .finish(finish)
}

/// `payroll.pdfo_rate`.
pub const PDFO_RATE: RateTimesBaseByKey = tax_rule(
    "payroll.pdfo_rate",
    "ПДФО із зарплати дорівнює базі (з урахуванням ПСП) × ставка місяця",
    "ПКУ п. 167.1 (18 %), пп. 164.6 (база — дохід, зменшений на ПСП), ст. 169 (ПСП); Дія Сіті — пп. 170.14¹.2 (перевіряє крок закриття «Перевірка вимог Дія Сіті»)",
    &[("tax", tax::PDFO)],
    pdfo_key,
)
.meta(|m| {
    common_meta(
        m.norm(Basis::verified("ПКУ", "п. 167.1", 2026, 11, 1))
            .also(Basis::verified("ПКУ", "пп. 164.6", 2026, 11, 1)),
    )
    .accounts(&module_sdk_ledger::core_catalogs::tax_account_scope(&[]))
});

/// `payroll.df4_code_rate` (a second line of defence behind `rules::pdfo_by_code`): the PDFO of an
/// income feature with one rate (4ДФ графа 4а of the row) is its base (графа 3а, grossed up where
/// the norm says so) × the rate, summed over the documents of an employee's month.
pub const DF4_CODE_RATE: RateTimesBaseByKey = RateTimesBase::per_key(
    "payroll.df4_code_rate",
    "ПДФО рядка 4ДФ ознаки з однією ставкою дорівнює доходу ознаки × ставка",
    "Порядок заповнення податкового розрахунку (наказ Мінфіну № 4 у ред. № 243), додаток 4ДФ, графа 4а — податок, нарахований з доходу графи 3а ознаки рядка; ПКУ п. 167.1 (18 %), п. 164.5 (коефіцієнт для негрошового доходу й добових понад норму)",
    TAXES,
    "base",
    "amount",
    KeyRateOf::Custom(df4_code_key),
)
.key(&["employee", "tax", "actionPeriod", "incomeFeature"])
.period_dim("actionPeriod")
.when(&[("tax", tax::PDFO)])
.message(message)
.cause("ПДФО ознаки доходу не дорівнює доходу ознаки × ставка: документ розподілив податок між ознаками не за ставками або норму змінено після проведення")
.finish(finish)
.meta(|m| {
    common_meta(m.norm(Basis::verified("ПКУ", "п. 167.1", 2026, 11, 1)).also(Basis::new(
        "Порядок заповнення та подання податкового розрахунку (наказ Мінфіну від 13.01.2015 № 4)",
        "у ред. наказу № 243, додаток 4ДФ, графа 4а (норму ще звіряємо)",
    )))
    .outcome(Outcome::Warn)
    .accounts(&module_sdk_ledger::core_catalogs::tax_account_scope(&[]))
});

/// `payroll.military_levy_rate`.
pub const MILITARY_LEVY_RATE: RateTimesBaseByKey = tax_rule(
    "payroll.military_levy_rate",
    "Військовий збір із зарплати дорівнює базі × ставка місяця",
    "ПКУ п. 16¹ підрозд. 10 розд. XX, пп. 1.2 (об'єкт — доходи ст. 163), пп. 1.3 пп. 1 (5 % з 01.12.2024, ред. Закону № 4015-IX; до того — 1,5 %)",
    &[("tax", tax::MILITARY_LEVY)],
    military_levy_key,
)
.meta(|m| {
    common_meta(
        m.norm(Basis::verified(
            "ПКУ",
            "п. 16¹ підрозд. 10 розд. XX, пп. 1.3 пп. 1",
            2026,
            11,
            1,
        ))
        .also(Basis::new(
            "Закон № 4015-IX",
            "розд. II п. 1 (набрання чинності — 01.12.2024, перевірити)",
        )),
    )
    .accounts(&module_sdk_ledger::core_catalogs::tax_account_scope(&[]))
});

/// `payroll.esv_rate`.
pub const ESV_RATE: RateTimesBaseByKey = tax_rule(
    "payroll.esv_rate",
    "ЄСВ на зарплату дорівнює базі місяця × ставка (22 %, працівника з інвалідністю — 8,41 %, підприємства громадських організацій осіб з інвалідністю — 5,3 % або 5,5 %)",
    "Закон № 2464-VI ст. 8 ч. 5 абз. 1 (22 %), ч. 13 (8,41 % — особи з інвалідністю), ч. 14 (5,3 % і 5,5 %); Дія Сіті — ч. 14¹ (мінімальний внесок, перевіряє крок закриття «Перевірка вимог Дія Сіті»)",
    &[("tax", tax::ESV)],
    esv_key,
)
.meta(|m| {
    common_meta(
        m.norm(Basis::verified(
            "Закон № 2464-VI",
            "ст. 8 ч. 5 абз. 1",
            2026,
            11,
            1,
        ))
        .also(Basis::verified(
            "Закон № 2464-VI",
            "ст. 8 ч. 13",
            2026,
            11,
            1,
        )),
    )
    .accounts(&module_sdk_ledger::core_catalogs::tax_account_scope(&[]))
});
