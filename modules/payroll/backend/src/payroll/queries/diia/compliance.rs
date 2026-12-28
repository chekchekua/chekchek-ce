//! A month's requirements of ст. 5 Закону № 1667-IX: an average monthly pay of the specialists of
//! at least the equivalent of 1 200 € (by the rule of `diia_decisions::AVG_PAY_RULE`) and at least
//! 9 specialists by the daily average; also the manual records of Мінцифри and whether the computed
//! state is outdated.

use std::collections::{BTreeMap, HashMap};

use crate::payroll::model::norms as keys;
use chrono::NaiveDate;
use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::closing::StepOutdated;
use module_sdk_ledger::info::InfoSource;
use module_sdk_ledger::kernel::{AvgHeadcount, CurAmount, Days, FxRate};
use module_sdk_ledger::prelude::*;

use crate::domain::count::Tally;
use crate::hr::{Employee, EmploymentType};
use crate::payroll::domain::diia_decisions;
use crate::payroll::model::catalogs::accrual_kind::Kinds;
use crate::payroll::queries::diia::cards::{CARDS_DIGEST, Cards, CardsRead, gig_contracts};
use crate::payroll::queries::diia::{EUR, PersonPay, is_specialist, preferential_pay};
use crate::payroll::registers::diia_city_compliance::{COMPLIANCE, def as compliance_def};
use crate::payroll::registers::diia_city_surcharge::SURCHARGES;
use crate::payroll::registers::diia_city_tax_debt::{TAX_DEBT, def as tax_debt_def};
use crate::payroll::registers::info_mark;

/// The code of the closing step «Перевірка вимог Дія Сіті», which writes [`COMPLIANCE`] and
/// [`SURCHARGES`].
pub const DIIA_CITY_CHECK: &str = "payroll.diia_city_check";

/// The surcharges of a person for a month that does not comply ([`month_surcharges`]).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PersonSurcharge {
    pub pdfo: Amount,
    /// Negative for a storno.
    pub esv: Amount,
    /// The ordinary ESV base of the specialist records: that of ч. 5 ст. 8 with the top-up to the
    /// minimum wage. `None` if the person has no ESV surcharge, because the step writes the base of
    /// every person who has one.
    pub esv_base: Option<Amount>,
}

/// Surcharges of a month that does not comply, by person ([`Employee::person_key`]), written by the
/// step `payroll.diia_city_check` to the register [`SURCHARGES`]. Empty for a month that complies
/// and before the step has run.
pub fn month_surcharges(
    ctx: &ReadCtx<'_>,
    org: &Id,
    p: Period,
) -> Result<BTreeMap<String, PersonSurcharge>> {
    let mut out = BTreeMap::new();
    let Some(rec) = ctx
        .slice_last(SURCHARGES, Some(org), p.first_day(), &[])?
        .filter(|r| r.period == p.first_day() && r.recorder.is_some())
    else {
        return Ok(out);
    };
    let amount = |v: &Value, k: &str| -> Result<Amount> {
        Ok(match v.get(k) {
            Some(x) if !x.is_null() => serde_json::from_value(x.clone())?,
            _ => Amount::ZERO,
        })
    };
    for p in rec
        .value
        .get("persons")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(emp) = p
            .get("employee")
            .cloned()
            .map(serde_json::from_value::<Id>)
            .transpose()?
        else {
            continue;
        };
        let key = Employee::load(ctx, &emp)?.person_key();
        let person: &mut PersonSurcharge = out.entry(key).or_default();
        person.pdfo += amount(p, "surcharge")?;
        person.esv += amount(p, "esvSurcharge")?;
        if p.get("esvBase").is_some_and(|v| !v.is_null()) {
            *person.esv_base.get_or_insert(Amount::ZERO) += amount(p, "esvBase")?;
        }
    }
    Ok(out)
}

/// Why the result of the step `payroll.diia_city_check` for month `p` (its computed records of
/// [`COMPLIANCE`] and [`SURCHARGES`]) cannot be used until the month is closed again; `None` while it
/// can, or if the month has no computed record. A manual record (data of Мінцифри) is not checked.
///
/// The state of the closed month answers, the one the screen «Закриття» shows
/// (`module_sdk_ledger::closing::step_outdated`), so the report and the screen never disagree: a
/// document of the month changed, or a card in what the step read of it
/// ([`super::cards::changed_cards`]). The result is **never recomputed here**: recomputing the step
/// (2,7 s on `demo_it_diia`) belongs to the closing.
pub fn outdated(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<Option<StepOutdated>> {
    if computed_record(ctx, org, p)?.is_none() {
        return Ok(None);
    }
    module_sdk_ledger::closing::step_outdated(ctx, org, p, DIIA_CITY_CHECK)
}

/// Whether the computed result of month `p` is [`outdated`].
pub fn computed_outdated(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<bool> {
    Ok(outdated(ctx, org, p)?.is_some())
}

/// What the step wrote for a month about its own reading.
pub(super) struct ComputedRecord {
    /// The digest of the cards read ([`CARDS_DIGEST`]); `None` for a month without income and
    /// in a record of a release that wrote none.
    pub digest: Option<String>,
    /// The ordinary ESV was due for the month, so the step read the grounds of its minimum base
    /// (ч. 5, 13 ст. 8 Закону № 2464-VI) and not only those of the requirements.
    pub ordinary_esv: bool,
}

/// The record the step computed for month `p`, if any.
pub(super) fn computed_record(
    ctx: &ReadCtx<'_>,
    org: &Id,
    p: Period,
) -> Result<Option<ComputedRecord>> {
    let of_month = |code: &str| -> Result<Option<Value>> {
        Ok(ctx
            .slice_last(code, Some(org), p.first_day(), &[])?
            .filter(|r| r.period == p.first_day() && r.recorder.is_some())
            .map(|r| r.value))
    };
    let compliance = of_month(COMPLIANCE)?;
    let surcharges = of_month(SURCHARGES)?;
    if compliance.is_none() && surcharges.is_none() {
        return Ok(None);
    }
    let minimum = match &compliance {
        Some(v) => compliance_mark(v, "esvMinimum")?,
        None => None,
    };
    Ok(Some(ComputedRecord {
        digest: compliance
            .iter()
            .chain(surcharges.iter())
            .find_map(|v| v.get(CARDS_DIGEST).and_then(Value::as_str))
            .map(str::to_string),
        ordinary_esv: surcharges.is_some() || minimum == Some(false),
    }))
}

/// The error of a report that would take the surcharges of month `p`, which are [`outdated`] for the
/// reason `why`.
pub fn outdated_error(p: Period, why: &StepOutdated) -> Error {
    let month = p.label_ua();
    Error::business(match why {
        StepOutdated::Cards(text) => format!(
            "Донарахування Дія Сіті за {month} застаріли. {text}. Донарахування мають відповідати нарахуванням місяця (пп. 170.14¹.5 ПКУ, ч. 14¹ ст. 8 Закону № 2464-VI) — закрийте місяць повторно"
        ),
        StepOutdated::NotClosed | StepOutdated::Data => format!(
            "Донарахування Дія Сіті за {month} застаріли: дані місяця змінено після кроку закриття «Перевірка вимог Дія Сіті», а донарахування мають відповідати нарахуванням місяця (пп. 170.14¹.5 ПКУ, ч. 14¹ ст. 8 Закону № 2464-VI) — закрийте місяць повторно"
        ),
    })
}

/// The tax debt mark of a month (register [`TAX_DEBT`], `payroll.diiaCityTaxDebt.set`). With it the
/// accountant states, and gives the ground, that in the month the resident had a tax debt of over
/// 10 minimum wages for more than 30 days (п. 10 ч. 2 ст. 5 Закону № 1667-IX).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaxDebtMark {
    pub tax_debt: bool,
    pub comment: String,
}

/// The mark of the tax debt of month `p`, if the accountant entered one.
pub fn tax_debt_mark(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    p: Period,
) -> Result<Option<TaxDebtMark>> {
    ctx.slice_last(TAX_DEBT, Some(org), p.first_day(), &[])?
        .filter(|r| r.period == p.first_day())
        .map(|r| {
            // `payroll.diiaCityTaxDebt.set` writes a reason with every mark.
            let Some(comment) = r.value.get("comment").and_then(Value::as_str) else {
                return Err(Error::internal(format!(
                    "«Податковий борг» за {}: запис без підстави",
                    p.label_ua()
                )));
            };
            Ok(TaxDebtMark {
                tax_debt: info_mark(&tax_debt_def(), &r.value, "taxDebt")? == Some(true),
                comment: comment.to_string(),
            })
        })
        .transpose()
}

/// Whether month `p` is marked with the tax debt of п. 10 ч. 2 ст. 5 Закону № 1667-IX.
pub fn has_tax_debt(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    p: Period,
) -> Result<bool> {
    Ok(tax_debt_mark(ctx, org, p)?.is_some_and(|m| m.tax_debt))
}

/// The two results of a month of a resident: the requirements of the two laws differ, so
/// do the taxes they govern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonthResult {
    /// The resident meets the requirements of п. 2, 3 ч. 1 ст. 5 Закону № 1667-IX (the requirement
    /// of 9 specialists, or the transition period, пп. 170.14¹.6), so the PDFO rate of 5 % stays:
    /// пп. 170.14¹.5 ПКУ names only п. 2, 3 ч. 1.
    pub compliant: bool,
    /// In addition to that, there is no tax debt of п. 10 ч. 2 ст. 5, so the minimum contribution
    /// of ч. 14¹ абз. 1 ст. 8 Закону № 2464-VI stays. Otherwise the ordinary ESV of ч. 5 (ч. 13)
    /// ст. 8 is due.
    pub esv_minimum: bool,
}

impl MonthResult {
    /// The results as the requirement flags give them, before the tax debt mark applies.
    pub fn of(compliant: bool) -> Self {
        MonthResult {
            compliant,
            esv_minimum: compliant,
        }
    }

    /// Applies the month's tax debt mark to the results: a debt takes away the minimum
    /// contribution, but the PDFO rate of 5 % stays.
    pub fn with_tax_debt(self, tax_debt: bool) -> Self {
        MonthResult {
            esv_minimum: self.esv_minimum && !tax_debt,
            ..self
        }
    }
}

/// The results of month `p`, taken from its record of [`COMPLIANCE`] and the tax debt mark
/// ([`has_tax_debt`]). The record is either computed by the step `payroll.diia_city_check`
/// (`compliant`) or manual. A manual record has the requirement flags: a flag that is not set
/// counts as met, and the number of specialists does not count in the transition period. `None` if
/// the month has no record (not checked yet, or before the start of accounting). Every consumer
/// reads the results here: the minimum contribution of the average pay and of the vacation reserve,
/// the outdated check and the signals.
pub fn stored_result(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    p: Period,
    transition: bool,
) -> Result<Option<MonthResult>> {
    let Some(r) = ctx
        .slice_last(COMPLIANCE, Some(org), p.first_day(), &[])?
        .filter(|r| r.period == p.first_day())
    else {
        return Ok(None);
    };
    let flag = |k: &str| compliance_mark(&r.value, k);
    let compliant = match flag("compliant")? {
        Some(c) => c,
        // A manual record has the flags of the requirements only.
        None => {
            flag("avgPayOk")? != Some(false) && (transition || flag("headcountOk")? != Some(false))
        }
    };
    Ok(Some(
        MonthResult::of(compliant).with_tax_debt(has_tax_debt(ctx, org, p)?),
    ))
}

/// A manual record of the compliance of a month, if any (`payroll.diiaCityCompliance.set`).
pub fn manual_compliance(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    p: Period,
) -> Result<Option<Value>> {
    let Some(r) = ctx
        .slice_last(COMPLIANCE, Some(org), p.first_day(), &[])?
        .filter(|r| r.period == p.first_day() && r.recorder.is_none())
    else {
        return Ok(None);
    };
    Ok((compliance_mark(&r.value, "manual")? == Some(true)).then_some(r.value))
}

/// Reads a mark of a `payroll.diia_city_compliance` record (`avgPayOk`, `headcountOk`, `compliant`,
/// `manual`…) strictly ([`info_mark`]): `None` if it is blank, and an error that names it if it is
/// damaged.
pub fn compliance_mark(value: &Value, key: &str) -> Result<Option<bool>> {
    info_mark(&compliance_def(), value, key)
}

/// Removes the record that an earlier run of the step wrote for the month, and keeps a manual
/// record. Otherwise a run that now writes nothing (no specialists, no rate) would leave the old
/// record behind. The step clears its module's registers through its context
/// (`StepCtx::clear_info`).
pub(crate) fn clear_computed(cx: &mut StepCtx<'_, '_>, org: &Id, p: Period) -> Result<()> {
    cx.clear_info(COMPLIANCE, org, p.first_day(), InfoSource::Recorded)?;
    cx.clear_info(SURCHARGES, org, p.first_day(), InfoSource::Any)?;
    Ok(())
}

/// Removes the manual record of a month (`payroll.diiaCityCompliance.set {clear: true}`); `true` when
/// there was one.
pub fn clear_manual(tx: &mut WriteCtx<'_>, org: &Id, p: Period) -> Result<bool> {
    let n = tx.delete_info_records(COMPLIANCE, Some(org), p.first_day(), InfoSource::Manual)?;
    Ok(n > 0)
}

/// The НБУ euro rate in force on `date`: the last rate set on or before the date, but no older than
/// the last working day before it. A rate set before days off is in force during them
/// ([`module_sdk_ledger::fx::fresh_rate_since`]), but a rate from a year ago does not count.
pub fn eur_rate_on(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    date: NaiveDate,
) -> Result<Option<FxRate>> {
    let Some(rec) = ctx.slice_last(
        module_sdk_ledger::info::EXCHANGE_RATES,
        None,
        date,
        &[EUR.as_str()],
    )?
    else {
        return Ok(None);
    };
    let cal = NormCalendar::load(ctx)?;
    if rec.period < module_sdk_ledger::fx::fresh_rate_since(&cal, date) {
        return Ok(None);
    }
    Ok(rec
        .value
        .get("rate")
        .cloned()
        .map(serde_json::from_value::<Rate>)
        .transpose()?
        // A zero or negative rate is not a rate (FxRate is positive).
        // saturate: a value the program wrote itself (an id, a date, a code of its own JSON): an
        // unreadable one is treated as absent
        .and_then(|r| FxRate::new(EUR, r, rec.period).ok()))
}

/// Converts hryvnias into euro at the rate. The result is rounded to the cent by the program's
/// money rule, half away from zero ([`FxRate::to_currency`], `Rounding::Kopeck`), because ст. 5
/// ч. 1 п. 2 Закону № 1667-IX names no rounding (scenario
/// `payroll/diia-city-avg-eur-half-cent-away-from-zero`).
fn in_eur(uah: Amount, rate: FxRate) -> CurAmount {
    rate.to_currency(uah)
}

/// The thresholds of the requirements of ст. 5 ч. 1 п. 2, 3 Закону № 1667-IX in force in a month.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thresholds {
    /// The minimum average monthly pay of the specialists, euro (`payroll.diia_min_avg_pay_eur`).
    pub min_avg_eur: CurAmount,
    pub min_specialists: i64,
}

impl Thresholds {
    pub fn on(ctx: &ReadCtx<'_>, date: NaiveDate) -> Result<Self> {
        // The number of specialists is a whole number of persons: the key reads it that way, and
        // `norms.versions.set` refuses any other value. Before 01.01.2022 there is no Дія Сіті
        // regime, so the norms are not in force.
        let (Some(min_specialists), Some(min_avg_eur)) = (
            keys::DIIA_MIN_SPECIALISTS.on(ctx, date)?,
            keys::DIIA_MIN_AVG_PAY_EUR.on(ctx, date)?,
        ) else {
            return Err(Error::business(keys::DIIA_BEFORE_2022));
        };
        Ok(Thresholds {
            min_avg_eur,
            min_specialists: i64::from(min_specialists),
        })
    }
}

/// The compliance of a month computed from the books.
#[derive(Debug, Clone, PartialEq)]
pub struct MonthCompliance {
    /// The preferential income accrued in the month (by the date of the documents), by person:
    /// the base of the PDFO surcharge (пп. 170.14¹.5) and of the average by the accruals.
    pub persons: BTreeMap<String, PersonPay>,
    /// The preferential pay paid in the month before the taxes are withheld, by person: the base
    /// of the average by the payments (п. 12 ч. 1 ст. 1 Закону № 1667-IX).
    pub paid: BTreeMap<String, PersonPay>,
    pub pay_total: Amount,
    /// The number of specialists paid (the divisor of the average by the payments).
    pub paid_specialists: i64,
    /// The average number of the specialists ([`diia_decisions::HEADCOUNT_DAILY_AVERAGE`]).
    pub specialists: AvgHeadcount,
    /// The average number in whole units compared with the threshold
    /// ([`diia_decisions::HEADCOUNT_WHOLE_UNITS`]) and its parts.
    pub headcount: DiiaHeadcount,
    /// The average by the payments, hryvnias.
    pub avg_pay: Amount,
    /// The НБУ euro rate on the first day of the month, or `None` if it is not set.
    pub rate: Option<FxRate>,
    /// The average by the payments in euro, or `None` if there is no rate or no payment.
    pub avg_pay_eur: Option<CurAmount>,
    /// The preferential accruals of the month and the specialists accrued.
    pub accrued_total: Amount,
    pub accrued_specialists: i64,
    /// The average by the accruals, hryvnias and euro (the letter of Мінцифри of
    /// 20.02.2023).
    pub avg_accrued: Amount,
    pub avg_accrued_eur: Option<CurAmount>,
    pub thresholds: Thresholds,
    /// The threshold in hryvnias (1 200 € × the rate), or `None` if there is no rate.
    pub threshold_uah: Option<Amount>,
    /// Whether each average reaches the threshold. `None` if that is not known (no rate, or nothing
    /// paid or accrued).
    pub reached: AvgReached,
    /// Whether the requirement of 1 200 € is met, by [`diia_decisions::AVG_PAY_RULE`]; `None` if
    /// not known.
    pub avg_pay_ok: Option<bool>,
    pub headcount_ok: bool,
    /// The salary paid in the month to specialists that has no accrual document in the database
    /// (the salary of an opening balance, Кт 661 «Введення залишків»): the net amount paid and the
    /// persons. The amount before taxes is not known, so the average by the payments leaves this
    /// salary out, and the report says so.
    pub unsourced_paid: Amount,
    pub unsourced_persons: i64,
    /// The digest of the employee cards and accrual kinds that the result was computed from, with
    /// the codes of the employees ([`CardsRead`], read once together with them). The step writes
    /// them in its record.
    pub cards: CardsRead,
}

impl MonthCompliance {
    /// Preferential income was accrued, but none paid in the month
    /// ([`diia_decisions::NO_PAYMENTS_NOT_CHECKED`]).
    pub fn no_payments(&self) -> bool {
        self.paid.is_empty() && !self.persons.is_empty()
    }

    /// Whether there is nothing to assess the requirement of 1 200 € on, by
    /// [`diia_decisions::AVG_PAY_RULE`]. By the payments, this is a month with accruals but no
    /// payment ([`diia_decisions::NO_PAYMENTS_NOT_CHECKED`]). By the accruals, it is a month with
    /// payments (for an earlier month) but no preferential accrual, so there is nothing to
    /// surcharge either.
    pub fn avg_unchecked(&self) -> bool {
        match diia_decisions::AVG_PAY_RULE {
            diia_decisions::AvgPayRule::Accruals => {
                self.persons.is_empty() && !self.paid.is_empty()
            }
            diia_decisions::AvgPayRule::Payments | diia_decisions::AvgPayRule::Either => {
                self.no_payments() && diia_decisions::NO_PAYMENTS_NOT_CHECKED
            }
        }
    }

    /// The requirement of 1 200 € is met by the accruals only, the payments of the month are
    /// below the threshold or missing ([`diia_decisions::AvgPayRule::Either`]).
    pub fn met_by_accruals_only(&self) -> bool {
        self.avg_pay_ok == Some(true) && self.reached.paid != Some(true)
    }
}

/// Whether each of the month's two averages reaches 1 200 €. `None` if an average is unknown (no
/// payment, no accrual).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AvgReached {
    /// The average by the payments.
    pub paid: Option<bool>,
    /// The average by the accruals.
    pub accrued: Option<bool>,
}

/// The requirement of 1 200 € from the two averages by the rule of the program
/// ([`diia_decisions::AVG_PAY_RULE`]).
pub fn avg_pay_by_rule(averages: AvgReached) -> Option<bool> {
    let AvgReached { paid, accrued } = averages;
    match diia_decisions::AVG_PAY_RULE {
        // There is no payment in the month and the accruals are below the threshold: neither number
        // reaches it, so the requirement is not met.
        diia_decisions::AvgPayRule::Payments => paid.or(accrued.filter(|ok| !ok)),
        diia_decisions::AvgPayRule::Accruals => accrued,
        diia_decisions::AvgPayRule::Either => match (paid, accrued) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (Some(false), _) => Some(false),
            // no payment: unchecked ([`diia_decisions::NO_PAYMENTS_NOT_CHECKED`])
            (None, _) => None,
        },
    }
}

/// `sum / count` to the kopeck, zero for no one.
fn average(sum: Amount, count: i64) -> Amount {
    if count > 0 {
        Amount::new(sum.decimal() / Decimal::from(count))
    } else {
        Amount::ZERO
    }
}

/// Computes the compliance of month `p`. It takes two averages: the preferential pay of the
/// specialists paid in the month divided by the number of specialists paid, and the preferential
/// accruals of the month divided by the number of specialists accrued. Both are in euro at the
/// official НБУ rate «станом на перше число відповідного календарного місяця» (ст. 5 ч. 1 п. 2
/// Закону № 1667-IX, текст звірено). [`diia_decisions::AVG_PAY_RULE`] decides whether the
/// requirement is met, and [`month_headcount`] gives the average number of specialists.
pub fn month_compliance(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<MonthCompliance> {
    let rate = eur_rate_on(ctx, p.first_day())?;
    let persons = preferential_pay(ctx, org, p.last_day(), None, &[], &mut |m| Ok(m == p))?;
    let (paid, unsourced, cards) = preferential_paid(ctx, org, p)?;
    let pay_total: Amount = paid.values().map(|x| x.amount).sum();
    let paid_specialists = paid.iter().tally();
    let avg_pay = average(pay_total, paid_specialists);
    let accrued_total: Amount = persons.values().map(|x| x.amount).sum();
    let accrued_specialists = persons.iter().tally();
    let avg_accrued = average(accrued_total, accrued_specialists);
    let eur = |avg: Amount, n: i64| rate.filter(|_| n > 0).map(|r| in_eur(avg, r));
    let avg_pay_eur = eur(avg_pay, paid_specialists);
    let avg_accrued_eur = eur(avg_accrued, accrued_specialists);
    let headcount = if diia_decisions::HEADCOUNT_DAILY_AVERAGE {
        month_headcount(ctx, org, p)?
    } else {
        DiiaHeadcount::of_persons(accrued_specialists)
    };
    let specialists = headcount.total;
    let thresholds = Thresholds::on(ctx, p.first_day())?;
    let reaches = |a: CurAmount| -> Result<bool> {
        Ok(a.checked_cmp(thresholds.min_avg_eur)? != std::cmp::Ordering::Less)
    };
    let reached = AvgReached {
        paid: avg_pay_eur.map(reaches).transpose()?,
        accrued: avg_accrued_eur.map(reaches).transpose()?,
    };
    Ok(MonthCompliance {
        avg_pay_ok: avg_pay_by_rule(reached),
        reached,
        threshold_uah: rate
            .map(|r| r.convert(thresholds.min_avg_eur))
            .transpose()?,
        headcount_ok: headcount.compared() >= Decimal::from(thresholds.min_specialists),
        headcount,
        persons,
        paid,
        pay_total,
        paid_specialists,
        specialists,
        avg_pay,
        rate,
        avg_pay_eur,
        accrued_total,
        accrued_specialists,
        avg_accrued,
        avg_accrued_eur,
        thresholds,
        unsourced_paid: unsourced.values().copied().sum(),
        unsourced_persons: unsourced.iter().tally(),
        cards,
    })
}

/// What [`preferential_paid`] gives: the preferential pay paid by person, the salary paid without
/// an accrual document by person, and the cards read ([`CardsRead`]). The preferential pay is that
/// of the specialists paid in month `p`, before the taxes are withheld, by person. It serves the
/// average by the payments ([`diia_decisions::AVG_PAY_RULE`]; Закон № 1667-IX ст. 1 ч. 1 п. 12 —
/// «сума всіх виплат у вигляді винагороди (заробітної плати) (до утримання податків …), здійснених
/// … у відповідному календарному місяці»). Every row of a posted «Виплата зарплати» dated in the
/// month is spread over the accrual documents it pays, exactly as 4ДФ графа 3 does
/// ([`crate::payroll::regforms::paid::spread_payments`]: a payment for the month pays the monthly
/// payroll and the vacation, first-half and dismissal accruals of the month). Of each part paid,
/// the preferential PDFO-taxed kinds count in the share that was paid. A payment without an accrual
/// document (the salary of an opening balance) is not counted, because its amount before taxes is
/// not in the database. It is returned separately (net, by person) for the warning of the report.
type PaidOfMonth = (
    BTreeMap<String, PersonPay>,
    BTreeMap<String, Amount>,
    CardsRead,
);

fn preferential_paid(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<PaidOfMonth> {
    use crate::payroll::regforms::paid::{
        PaidPiece, first_paid_month, month_payments, spread_payments,
    };
    // The cards read once: the kinds, the employees and their digest.
    let read = Cards::now(ctx, org)?;
    let cards = read.of_month(ctx, org, p)?.read;
    let kinds = Kinds::of_items(&read.kinds)?;
    let employees: HashMap<Id, Employee> = read
        .employees
        .iter()
        .map(|item| Employee::from_item(item).map(|e| (e.id, e)))
        .collect::<Result<_>>()?;
    let specialist = |id: &Id| employees.get(id).filter(|e| is_specialist(e));
    let preferential = |k: &Id| {
        kinds
            .get(k)
            .is_some_and(|k| k.diia_preferential && k.pdfo && !k.tax_only)
    };
    let first = first_paid_month(ctx, &month_payments(ctx, org, p)?, p)?;
    // Person → (employee, name, unrounded preferential pay).
    let mut paid: BTreeMap<String, (Id, String, Decimal)> = BTreeMap::new();
    let mut unsourced: BTreeMap<String, Amount> = BTreeMap::new();
    spread_payments(ctx, org, &kinds, first, p, &mut |piece| {
        match piece {
            PaidPiece::Part {
                pay,
                employee,
                part,
                share,
                ..
            } if Period::of(pay.date) == p => {
                if let Some(emp) = specialist(&employee) {
                    let gross: Amount = part
                        .rows
                        .iter()
                        .filter(|a| preferential(&a.kind))
                        .map(|a| a.amount)
                        .sum();
                    paid.entry(emp.person_key())
                        .or_insert_with(|| (emp.id, emp.name.clone(), Decimal::ZERO))
                        .2 += gross.decimal() * share;
                }
            }
            PaidPiece::Unsourced {
                pay,
                employee,
                amount,
                ..
            } if Period::of(pay.date) == p => {
                if let Some(emp) = specialist(&employee) {
                    *unsourced.entry(emp.person_key()).or_default() += amount;
                }
            }
            // Another month; the fees and the rest of a payment are not the pay of the month.
            PaidPiece::Part { .. }
            | PaidPiece::Unsourced { .. }
            | PaidPiece::Fee { .. }
            | PaidPiece::BankRest { .. }
            | PaidPiece::Excess { .. } => {}
        }
        Ok(())
    })?;
    let out: BTreeMap<String, PersonPay> = paid
        .into_iter()
        .map(|(key, (employee, name, amount))| {
            (
                key,
                PersonPay {
                    employee,
                    name,
                    amount: Amount::new(amount),
                },
            )
        })
        .filter(|(_, p)| !p.amount.is_zero())
        .collect();
    unsourced.retain(|_, a| !a.is_zero());
    Ok((out, unsourced, cards))
}

/// The average number of specialists in a month and its two parts, each both unrounded and in whole
/// units: the staff (Інструкція № 286 п. 3.2) and the gig specialists (п. 3.3, counted like persons
/// under civil-law contracts; the letter of Мінцифри of 20.02.2023 refers to п. 3.1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiiaHeadcount {
    pub staff: AvgHeadcount,
    pub gig: AvgHeadcount,
    /// `staff + gig`: one average of their person-days together.
    pub total: AvgHeadcount,
}

impl DiiaHeadcount {
    /// The number of the persons with preferential accruals (the alternative to the daily average).
    #[expect(
        clippy::expect_used,
        reason = "the average of a day: one day is not zero, AvgHeadcount::of is defined"
    )]
    fn of_persons(n: i64) -> Self {
        let persons = AvgHeadcount::of(n, Days::new(1)).expect("one day");
        DiiaHeadcount {
            staff: persons,
            gig: AvgHeadcount::ZERO,
            total: persons,
        }
    }

    /// Rounds one part to whole units by Інструкція № 286 п. 1.9 («у цілих одиницях») and the
    /// round-half-to-even rule of its додаток, п. 3 («440 : 176 = 2,5. При округленні — 2»), as
    /// J0500111 рядок 091 does ([`crate::hr::queries::headcount`]).
    pub fn whole(v: AvgHeadcount) -> i64 {
        v.whole()
    }

    /// The average number in whole units: each part is rounded separately, then the parts are added
    /// (п. 3.1 takes the sum of the indicators, each in whole units by п. 1.9; the додаток, п. 4:
    /// «471 + 2 + 7 = 480»). For example, 8 staff and a gig specialist for 19 of 31 days give 8 + 1
    /// = 9; 7,4 and 0,4 give 7 + 0 = 7.
    pub fn whole_total(&self) -> i64 {
        Self::whole(self.staff) + Self::whole(self.gig)
    }

    /// The number compared with the threshold of п. 3 ч. 1 ст. 5 ([`diia_decisions::HEADCOUNT_WHOLE_UNITS`]).
    pub fn compared(&self) -> Decimal {
        if diia_decisions::HEADCOUNT_WHOLE_UNITS {
            Decimal::from(self.whole_total())
        } else {
            self.total.decimal()
        }
    }

    /// The number as the messages show it: «9 (штатні 8 → 8, гіг-спеціалісти 0,61 → 1)».
    pub fn text(&self) -> String {
        if !diia_decisions::HEADCOUNT_WHOLE_UNITS {
            return self.total.format_ua();
        }
        if self.gig.is_zero() {
            return if self.staff.decimal() == Decimal::from(Self::whole(self.staff)) {
                self.whole_total().to_string()
            } else {
                format!(
                    "{} ({} у цілих одиницях)",
                    self.staff.format_ua(),
                    self.whole_total()
                )
            };
        }
        format!(
            "{} (штатні {} → {}, гіг-спеціалісти {} → {}; без округлення {})",
            self.whole_total(),
            self.staff.format_ua(),
            Self::whole(self.staff),
            self.gig.format_ua(),
            Self::whole(self.gig),
            self.total.format_ua()
        )
    }
}

/// The average number of specialists in month `p` ([`diia_decisions::HEADCOUNT_DAILY_AVERAGE`]). It
/// counts the staff on the list on every calendar day of the month (Інструкція № 286, as J0500111
/// рядок 091: [`crate::hr::headcount`]) and the gig specialists on every calendar day that a gig
/// contract is in force, and divides each by the number of calendar days in the month
/// ([`DiiaHeadcount`]). A gig specialist who is also on the resident's staff in the month counts
/// only as staff.
pub fn month_headcount(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<DiiaHeadcount> {
    let staff = crate::hr::headcount(ctx, org, p)?;
    let mut staff_persons = std::collections::BTreeSet::new();
    let mut gig_records: HashMap<Id, String> = HashMap::new();
    for e in Employee::list(ctx, org)? {
        if e.employment == EmploymentType::Gig {
            gig_records.insert(e.id, e.person_key());
        } else if e.is_main()
            && crate::hr::Timeline::load(ctx, org, &e)?.employed_any(p.first_day(), p.last_day())
        {
            staff_persons.insert(e.person_key());
        }
    }
    let mut gig_days: std::collections::BTreeSet<(String, NaiveDate)> = Default::default();
    if !gig_records.is_empty() {
        for g in gig_contracts(ctx, org, p.first_day(), p.last_day())? {
            let Some(key) = gig_records
                .get(&g.employee)
                .filter(|k| !staff_persons.contains(*k))
            else {
                continue;
            };
            let (from, to) = (g.from.max(p.first_day()), g.to.min(p.last_day()));
            for d in from.iter_days().take_while(|d| *d <= to) {
                gig_days.insert((key.clone(), d));
            }
        }
    }
    let days = Days::new(i64::from(p.days()));
    let gig = gig_days.iter().tally();
    // A month has days: the averages are defined
    // saturate: the default choice of the field when it is not set (the default of its
    // declaration).
    let avg = |person_days: i64| AvgHeadcount::of(person_days, days).unwrap_or(AvgHeadcount::ZERO);
    Ok(DiiaHeadcount {
        staff: avg(staff.days_on_list()),
        gig: avg(gig),
        total: avg(staff.days_on_list() + gig),
    })
}
