//! The check of one month ([`MonthCheck`]): the requirements of п. 2, 3 ч. 1 ст. 5 Закону № 1667-IX,
//! the surcharges of a month that does not meet them, the end of the transition period, the records
//! of the month and the annual limit.

use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use super::{
    Met, Posted, Reason, esv_why, month_surcharges_post, surcharge_entries_text,
    transition_end_warning, transition_followup,
};
use crate::domain::text::fmt_amount;
use crate::payroll::queries::diia::cards::{CARDS_DIGEST, CARDS_READ};
use crate::payroll::queries::diia::compliance::{
    MonthCompliance, MonthResult, TaxDebtMark, compliance_mark, manual_compliance,
    month_compliance, tax_debt_mark,
};
use crate::payroll::queries::diia::limit::{before_start_notice, limit_control, limit_message};
use crate::payroll::queries::diia::{DiiaMonth, Transition, group, month_regime};
use crate::payroll::registers::diia_city_compliance::COMPLIANCE;
use crate::payroll::registers::diia_city_surcharge::SURCHARGES;
use crate::payroll::reports::diia_city_limit::LIMIT_REPORT;
use crate::payroll::rules::notices::PayrollClosingNotice as N;

/// The result of the step for month `period` ([`super::DiiaCityCheck::assess`]).
pub(super) fn assess(ctx: ReadCtx<'_>, org: &Id, period: Period) -> Result<StepOutcome> {
    let Some(regime) = month_regime(&ctx, org, period)? else {
        return Ok(StepOutcome::skipped());
    };
    if let Some(notice) = regime_without_check(&regime, period) {
        let mut out = StepOutcome::default();
        out.diagnostics.push(notice.into());
        return Ok(out);
    }
    MonthCheck {
        found: month_compliance(&ctx, org, period)?,
        chart: ctx.chart()?,
        ctx,
        org,
        period,
        regime,
        out: StepOutcome::default(),
    }
    .run()
}

/// The month of a resident without the preferential rates: there is nothing to check.
fn regime_without_check(regime: &DiiaMonth, period: Period) -> Option<Notice> {
    if regime.defence_city {
        return Some(
            Notice::new(
                    N::DiiaDefenceCity,
                    format!(
                        "Резидент Дія Сіті одночасно має статус резидента Дефенс Сіті: за {} ПДФО 18 % і ЄСВ на загальних підставах, вимоги Дія Сіті не перевіряються",
                        period.label_ua()
                    ),
                )
                .cause("Закон № 4577-IX (з 05.10.2025): пп. 170.14¹.2 ПКУ і ч. 14¹ ст. 8 Закону № 2464-VI не застосовуються до резидента Дія Сіті, який одночасно має статус резидента Дефенс Сіті")
        );
    }
    if !regime.preferential {
        return Some(
            Notice::new(
                    N::DiiaStatusMonth,
                    format!(
                        "Статус резидента Дія Сіті набуто {}: за {} ПДФО 18 % і ЄСВ на загальних підставах, пільгові ставки — з наступного місяця",
                        module_sdk_ledger::kernel::format_date_ua(regime.status_date),
                        period.label_ua()
                    ),
                )
                .cause("ПКУ пп. 170.14¹.2: ставка 5 % застосовується з місяця, наступного за місяцем набуття статусу резидента")
        );
    }
    None
}

/// The month being checked. The steps add their notices and entries to `out`, in the order of the
/// step's diagnostics.
struct MonthCheck<'a> {
    ctx: ReadCtx<'a>,
    chart: Chart,
    org: &'a Id,
    period: Period,
    regime: DiiaMonth,
    found: MonthCompliance,
    out: StepOutcome,
}

/// How the month meets the requirements.
struct Verdict {
    /// The record entered by hand (data of Мінцифри).
    manual: Option<Value>,
    avg_by_hand: bool,
    avg_ok: bool,
    headcount_ok: bool,
    /// The accountant's mark of the tax debt of п. 10 ч. 2 ст. 5.
    tax_debt: Option<TaxDebtMark>,
    result: MonthResult,
}

/// The surcharges that the end of the transition period adds in January.
type OfTransition = (Amount, Amount, Vec<Value>);

impl MonthCheck<'_> {
    fn run(mut self) -> Result<StepOutcome> {
        if self.found.persons.is_empty() && self.found.paid.is_empty() {
            return self.month_without_income();
        }
        let Some(verdict) = self.verdict()? else {
            return Ok(self.out);
        };
        self.tax_debt_and_manual(&verdict);
        self.average_pay(&verdict);
        self.headcount(&verdict);

        let surcharge = if verdict.result.esv_minimum {
            self.compliant(&verdict);
            Posted::default()
        } else {
            self.surcharges(&verdict)?
        };
        let transition = self.end_of_transition(&verdict)?;

        self.record_compliance(&verdict, &surcharge, &transition);
        self.record_surcharges(&verdict, &surcharge);
        self.annual_limit()?;
        Ok(self.out)
    }

    fn notice(&mut self, n: Notice) {
        self.out.diagnostics.push(n.into());
    }

    /// The first month after the transition period checks the headcount even without preferential
    /// income («продовжує не відповідати»).
    fn month_without_income(mut self) -> Result<StepOutcome> {
        if self.regime.transition == Transition::FirstAfter {
            let by_hand = match manual_compliance(&self.ctx, self.org, self.period)? {
                Some(v) => compliance_mark(&v, "headcountOk")?,
                None => None,
            };
            // saturate: a requirement not marked by hand takes the value the check computed.
            let headcount_ok = by_hand.unwrap_or(self.found.headcount_ok);
            let (pdfo, esv, months) = self.followup(headcount_ok)?;
            if !months.is_empty() {
                let value = json!({
                    "specialists": self.found.specialists.hundredths().normalize().to_string(),
                    "specialistsWhole": self.found.headcount.whole_total(),
                    "headcountOk": self.found.headcount_ok,
                    "transition": false,
                    "transitionSurcharge": pdfo,
                    "transitionEsvSurcharge": esv,
                    "transitionMonths": months,
                });
                self.record(COMPLIANCE, value);
                return Ok(self.out);
            }
        }
        self.out.skipped = self.out.diagnostics.is_empty();
        Ok(self.out)
    }

    /// Assesses the requirements; `None` if the euro rate the average pay needs is missing.
    fn verdict(&mut self) -> Result<Option<Verdict>> {
        // A manual record (data of Мінцифри) is read before the rate: it does not need one.
        let manual = manual_compliance(&self.ctx, self.org, self.period)?;
        let by_hand = |k: &str| match &manual {
            Some(v) => compliance_mark(v, k),
            None => Ok(None),
        };
        let avg_by_hand = by_hand("avgPayOk")?;
        let Some(avg_ok) = avg_by_hand
            .or(self.found.avg_pay_ok)
            .or_else(|| self.average_unknown())
        else {
            return Ok(None);
        };
        // saturate: a requirement not marked by hand takes the value the check computed.
        let headcount_ok = by_hand("headcountOk")?.unwrap_or(self.found.headcount_ok);
        let compliant = avg_ok && (headcount_ok || self.regime.transition.within());

        // The minimum contribution also needs п. 10 ч. 2 ст. 5 (the accountant's mark of the tax
        // debt). The PDFO of 5 % does not: пп. 170.14¹.5 ПКУ names only п. 2, 3 ч. 1.
        let tax_debt = tax_debt_mark(&self.ctx, self.org, self.period)?.filter(|m| m.tax_debt);
        Ok(Some(Verdict {
            manual,
            avg_by_hand: avg_by_hand.is_some(),
            avg_ok,
            headcount_ok,
            result: MonthResult::of(compliant).with_tax_debt(tax_debt.is_some()),
            tax_debt,
        }))
    }

    /// The average pay by the accruals is not known. With only payments of an earlier month and no
    /// preferential accrual, there is nothing to assess and nothing to surcharge, so the
    /// requirement counts as met. Otherwise the euro rate is missing.
    fn average_unknown(&mut self) -> Option<bool> {
        let month = self.period.label_ua();
        if self.found.avg_unchecked() {
            self.notice(Notice::new(
                N::DiiaNoAccruals,
                format!(
                    "За {month} пільгових нарахувань спеціалістам немає (лише виплати за попередні місяці): вимогу щодо середньомісячної винагороди (п. 2 ч. 1 ст. 5 Закону № 1667-IX) не перевіряємо — донараховувати немає з чого",
                ),
            ));
            return Some(true);
        }
        let first = module_sdk_ledger::kernel::format_date_ua(self.period.first_day());
        let text = format!(
            "Курс євро НБУ на {first} не встановлено: відповідність вимогам Дія Сіті за {month} не перевірено"
        );
        // Outside the transition period the month cannot be closed without the check: the rates of
        // PDFO and ESV of the month depend on it.
        self.notice(if self.regime.transition.within() {
            Notice::new(N::DiiaRateMissing, text)
        } else {
            Notice::new(N::DiiaRateMissingBlocked, text)
                .cause("Поза перехідним періодом за місяць невідповідності вимогам донараховуються ПДФО і ЄСВ (пп. 170.14¹.5 ПКУ, ч. 14¹ ст. 8 Закону № 2464-VI)")
        });
        None
    }

    fn tax_debt_and_manual(&mut self, verdict: &Verdict) {
        let month = self.period.label_ua();
        if let Some(m) = &verdict.tax_debt {
            self.notice(
                Notice::new(
                    N::DiiaTaxDebt,
                    format!(
                        "За {month} позначено податковий борг понад 10 мінімальних заробітних плат довше 30 днів (п. 10 ч. 2 ст. 5 Закону № 1667-IX): мінімальний страховий внесок не застосовується — ЄСВ спеціалістів з фактичної бази; ставка ПДФО 5 % лишається. Підстава: {}",
                        m.comment
                    ),
                )
                .cause("Ч. 14¹ абз. 1 ст. 8 Закону № 2464-VI дає мінімальний страховий внесок лише резиденту, який у календарному місяці відповідав вимогам п. 2, 3 ч. 1 і п. 10 ч. 2 ст. 5 Закону № 1667-IX; інакше — ч. 5 (ч. 13) ст. 8. Пп. 170.14¹.5 ПКУ (донарахування ПДФО) податкового боргу не називає")
            );
        }
        if let Some(v) = &verdict.manual {
            // saturate: the comment of a decision taken by hand shows empty if none is entered.
            let comment = v.get("comment").and_then(Value::as_str).unwrap_or("");
            self.notice(Notice::new(
                N::DiiaManualCompliance,
                format!("Відповідність вимогам Дія Сіті за {month} встановлено вручну: {comment}"),
            ));
        }
    }

    /// The accruals decide, the payments of the month are for reference.
    fn average_pay(&mut self, verdict: &Verdict) {
        let c = &self.found;
        let (month, min) = (self.period.label_ua(), group(c.thresholds.min_avg_eur));
        let (accrued, paid) = (self.average_accrued(), self.average_paid());
        if !verdict.avg_by_hand && c.met_by_accruals_only() {
            self.notice(
                Notice::new(
                    N::DiiaAvgPayByAccruals,
                    format!(
                        "Середньомісячна винагорода спеціалістів за {month}: за нарахуваннями — {accrued}, вимогу {min} € виконано; за виплатами місяця — {paid} (довідково)"
                    ),
                )
                .cause("Вимогу 1 200 € програма оцінює за нарахуваннями за місяць і особами, яким їх здійснено, — практика Мінцифри й ДПС; визначення п. 12 ч. 1 ст. 1 Закону № 1667-IX говорить про виплати, здійснені в місяці, тому число за виплатами показано довідково"),
            );
        }
        if !verdict.avg_ok {
            let c = &self.found;
            let cause = format!(
                "Пільгові нарахування місяця {} грн {} спеціаліст(ам); виплати місяця {} грн {} спеціаліст(ам) (до утримання податків); вимогу оцінено за нарахуваннями; вимога діє і в перехідний період",
                fmt_amount(c.accrued_total),
                c.accrued_specialists,
                fmt_amount(c.pay_total),
                c.paid_specialists
            );
            self.notice(
                Notice::new(
                    N::DiiaAvgPayBelow,
                    format!(
                        "Середньомісячна винагорода спеціалістів за {month} за нарахуваннями — {accrued} — менша за {min} € (п. 2 ч. 1 ст. 5 Закону № 1667-IX); за виплатами місяця — {paid} (довідково)"
                    ),
                )
                .cause(cause),
            );
        }
    }

    fn average_paid(&self) -> String {
        let c = &self.found;
        match (c.avg_pay_eur, c.rate) {
            _ if c.paid_specialists == 0 => "пільгових виплат у місяці немає".to_string(),
            (Some(a), Some(r)) => format!(
                "{} € ({} грн за курсом {} на {})",
                eur(a),
                fmt_amount(c.avg_pay),
                // The NBU format «48,9000» (`FxRate: Display`), not «48.9».
                r,
                module_sdk_ledger::kernel::format_date_ua(self.period.first_day())
            ),
            _ => format!("{} грн", fmt_amount(c.avg_pay)),
        }
    }

    /// The second average goes by the accruals of the month (the letter of Мінцифри).
    fn average_accrued(&self) -> String {
        let c = &self.found;
        match c.avg_accrued_eur {
            _ if c.accrued_specialists == 0 => "пільгових нарахувань немає".to_string(),
            Some(a) => format!("{} € ({} грн)", eur(a), fmt_amount(c.avg_accrued)),
            None => format!("{} грн", fmt_amount(c.avg_accrued)),
        }
    }

    fn headcount(&mut self, verdict: &Verdict) {
        if verdict.headcount_ok {
            return;
        }
        let c = &self.found;
        let below = Notice::new(
            N::DiiaHeadcountBelow,
            format!(
                "Середньооблікова кількість спеціалістів за {}: {} — менше за {} (п. 3 ч. 1 ст. 5 Закону № 1667-IX; у цілих одиницях за Інструкцією № 286)",
                self.period.label_ua(),
                c.headcount.text(),
                c.thresholds.min_specialists
            ),
        );
        self.notice(if self.regime.transition.within() {
            below.cause("Перехідний період (рік набуття статусу за ч. 3 ст. 5 Закону № 1667-IX і наступний): вимога щодо кількості спеціалістів наслідків не має (пп. 170.14¹.6 ПКУ, абз. 4 ч. 14¹ ст. 8 Закону № 2464-VI); якщо її не виконано й після 31 грудня наступного року — донарахування за місяці невідповідності з останніх трьох")
        } else {
            below.cause("Поза перехідним періодом невиконання вимоги позбавляє пільгових ставок за місяць (пп. 170.14¹.5 ПКУ, ч. 14¹ ст. 8 Закону № 2464-VI)")
        });
    }

    /// Posts the surcharges of a month whose specialists lose the minimum contribution and tells
    /// the accountant of their totals.
    fn surcharges(&mut self, verdict: &Verdict) -> Result<Posted> {
        let compliant = verdict.result.compliant;
        let reason = if compliant {
            Reason::TaxDebt
        } else {
            Reason::Month
        };
        let posted = month_surcharges_post(
            &self.ctx,
            &self.chart,
            self.org,
            self.period,
            reason,
            true,
            &mut self.out,
        )?;
        if posted.pdfo.is_positive() {
            let entries =
                surcharge_entries_text(&self.ctx, &self.chart, self.org, self.period.last_day())?;
            self.notice(
                Notice::new(
                    N::DiiaPdfoSurcharge,
                    format!(
                        "Вимоги Дія Сіті за {} не виконано: донараховано ПДФО {} грн за рахунок резидента ({entries})",
                        self.period.label_ua(),
                        fmt_amount(posted.pdfo),
                    ),
                )
                .cause("ПКУ пп. 170.14¹.5: за місяць невідповідності податковий агент самостійно нараховує і сплачує ПДФО за ставкою 18 % за вирахуванням утриманих 5 % з пільгових доходів спеціалістів (після ПСП); з працівників не утримується (тимчасово); у 4ДФ донарахований ПДФО — у графі 4а рядка особи з ознакою доходу 101 / 102"),
            );
        }
        let why = esv_why(compliant, self.period);
        if posted.esv.is_positive() {
            self.notice(
                Notice::new(
                    N::DiiaEsvSurcharge,
                    format!(
                        "{why}: донараховано ЄСВ {} грн з фактичної бази спеціалістів",
                        fmt_amount(posted.esv)
                    ),
                )
                .cause("ч. 14¹ ст. 8 Закону № 2464-VI діє лише для резидента, який у календарному місяці відповідав вимогам п. 2, 3 ч. 1, п. 10 ч. 2 ст. 5 Закону № 1667-IX; інакше — ч. 5 (ч. 13) ст. 8: 22 % (8,41 %) з фактичної бази, з доведенням до мінімальної зарплати лише за основним місцем роботи за повний місяць"),
            );
        } else if posted.esv.is_negative() {
            // The minimum contribution charged by the payroll is above the ordinary ESV.
            self.notice(
                Notice::new(
                    N::DiiaEsvStorno,
                    format!(
                        "{why}: ЄСВ спеціалістів зменшено на {} грн — мінімальний страховий внесок замінено ЄСВ з фактичної бази",
                        fmt_amount(-posted.esv)
                    ),
                )
                .cause("ч. 14¹ ст. 8 Закону № 2464-VI діє лише для резидента, який у календарному місяці відповідав вимогам п. 2, 3 ч. 1, п. 10 ч. 2 ст. 5 Закону № 1667-IX; інакше — ч. 5 (ч. 13) ст. 8: для роботи не за основним місцем і неповного місяця 22 % з фактичної бази без доведення до мінімальної зарплати (абз. 3 ч. 5 ст. 8)"),
            );
        }
        Ok(posted)
    }

    fn compliant(&mut self, verdict: &Verdict) {
        let requirements = if verdict.tax_debt.is_some() {
            "Вимоги п. 2, 3 ч. 1 ст. 5 Закону № 1667-IX"
        } else {
            "Вимоги Дія Сіті"
        };
        let transition = if self.regime.transition.within() && !verdict.headcount_ok {
            " (перехідний період)"
        } else {
            ""
        };
        self.notice(Notice::new(
            N::DiiaCompliant,
            format!(
                "{requirements} за {} виконано: середньомісячна винагорода за нарахуваннями {}, за виплатами {} (довідково), середньооблікова кількість спеціалістів {}{transition}",
                self.period.label_ua(),
                self.average_accrued(),
                self.average_paid(),
                self.found.headcount.text(),
            ),
        ));
    }

    /// At the end of the transition period, December warns and January surcharges.
    fn end_of_transition(&mut self, verdict: &Verdict) -> Result<OfTransition> {
        match self.regime.transition {
            Transition::LastMonth => {
                let december = Met {
                    avg_pay: verdict.avg_ok,
                    headcount: verdict.headcount_ok,
                };
                transition_end_warning(&self.ctx, self.org, self.period, december, &mut self.out)?;
                Ok((Amount::ZERO, Amount::ZERO, Vec::new()))
            }
            Transition::FirstAfter => self.followup(verdict.headcount_ok),
            Transition::Outside | Transition::During => {
                Ok((Amount::ZERO, Amount::ZERO, Vec::new()))
            }
        }
    }

    fn followup(&mut self, headcount_ok: bool) -> Result<OfTransition> {
        transition_followup(
            &self.ctx,
            &self.chart,
            self.org,
            self.period,
            headcount_ok,
            &mut self.out,
        )
    }

    /// The computed record of the month; a manual one keeps its own values.
    fn record_compliance(
        &mut self,
        verdict: &Verdict,
        surcharge: &Posted,
        transition: &OfTransition,
    ) {
        if verdict.manual.is_some() {
            return;
        }
        let c = &self.found;
        let (transition_pdfo, transition_esv, transition_months) = transition;
        let value = json!({
            "payTotal": c.pay_total,
            "paidSpecialists": c.paid_specialists,
            "specialists": c.specialists.hundredths().normalize().to_string(),
            "specialistsWhole": c.headcount.whole_total(),
            "eurRate": c.rate.map(|r| r.rate().decimal().normalize().to_string()),
            "avgPayEur": c.avg_pay_eur.map(|a| a.amount().decimal().normalize().to_string()),
            "accruedTotal": c.accrued_total,
            "accruedSpecialists": c.accrued_specialists,
            "avgAccruedEur": c.avg_accrued_eur.map(|a| a.amount().decimal().normalize().to_string()),
            "avgPaidOk": c.reached.paid,
            "avgAccruedOk": c.reached.accrued,
            "avgPayOk": verdict.avg_ok,
            // Only a rule by the payments of the month leaves it unchecked for want of them.
            "noPayments": false,
            "headcountOk": c.headcount_ok,
            "transition": self.regime.transition.within(),
            "compliant": verdict.result.compliant,
            "taxDebtOk": verdict.tax_debt.is_none(),
            "esvMinimum": verdict.result.esv_minimum,
            "surcharge": surcharge.pdfo,
            "esvSurcharge": surcharge.esv,
            "transitionSurcharge": transition_pdfo,
            "transitionEsvSurcharge": transition_esv,
            "transitionMonths": transition_months,
            "persons": surcharge.persons,
            // What the fingerprint of the closing does not see: the cards the result depends on,
            // for the check of a closed month.
            CARDS_DIGEST: c.cards.digest,
            CARDS_READ: c.cards.codes,
        });
        self.record(COMPLIANCE, value);
    }

    /// The split of the surcharges by person for J0500111 (Д1, 4ДФ) also applies under a manual
    /// record «вимоги не виконано», which keeps its own values, and to the ESV of the tax debt.
    fn record_surcharges(&mut self, verdict: &Verdict, surcharge: &Posted) {
        if verdict.result.esv_minimum || surcharge.persons.is_empty() {
            return;
        }
        let value = json!({
            "surcharge": surcharge.pdfo,
            "esvSurcharge": surcharge.esv,
            "persons": surcharge.persons,
            CARDS_DIGEST: self.found.cards.digest,
            CARDS_READ: self.found.cards.codes,
        });
        self.record(SURCHARGES, value);
    }

    fn record(&mut self, register: &str, value: Value) {
        self.out.movements.info(InfoWrite {
            register: register.into(),
            org: Some(*self.org),
            period: self.period.first_day(),
            dims: Vec::new(),
            value,
        });
    }

    /// The annual limit (ПКУ пп. 170.14¹.3; a warning only).
    fn annual_limit(&mut self) -> Result<()> {
        let date = self.period.last_day();
        let Some(limit) = limit_control(&self.ctx, self.org, date, None, &[])? else {
            return Ok(());
        };
        let report = Link::Report {
            code: LIMIT_REPORT.into(),
            params: json!({"org": self.org, "date": date}),
        };
        // The year began before the start of accounting and a specialist has no opening income: the
        // control is not whole.
        if let Some(n) = limit.before_start.as_ref().and_then(before_start_notice) {
            self.notice(n.link(report.clone()));
        }
        for l in limit.lines.iter().filter(|l| l.excess.is_positive()) {
            self.notice(
                Notice::new(N::DiiaLimitExceeded, limit_message(&limit, l)).link(report.clone()),
            );
        }
        Ok(())
    }
}

fn eur(a: CurAmount) -> String {
    fmt_amount(a.amount())
}
