//! Closing step `payroll.diia_city_check` (order 28: it also posts the ESV surcharge to 23 / 91, so
//! it runs before the cost calculation 32–40). It computes the register
//! `payroll.diia_city_compliance` of a month, accrues the surcharges of a month that does not
//! comply and warns about the annual limit of the preferential income.

mod month;

use module_sdk_ledger::audit::CardHistory;
use module_sdk_ledger::closing::ChangedCards;
use module_sdk_ledger::core_catalogs::ExpenseItemData;
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::typed::TypedRow;

use crate::domain::text::fmt_amount;
use crate::payroll::documents::posting::{SubValues, entry, seeded};
use crate::payroll::domain::diia_decisions as decisions;
use crate::payroll::model::rates::Rates;
use crate::payroll::queries::diia::compliance::{
    clear_computed, compliance_mark, has_tax_debt, month_compliance,
};
use crate::payroll::queries::diia::surcharge::{EsvEntries, esv_surcharge, pdfo_surcharges};
use crate::payroll::queries::diia::{cards, month_regime};
use crate::payroll::registers::diia_city_compliance::COMPLIANCE;
use crate::payroll::rules::notices::PayrollClosingNotice as N;
use module_sdk_ledger::notice::Notice;

/// The step has notices for only one rule of [`decisions::AVG_PAY_RULE`]: the average pay of 1 200
/// € by the accruals of the month. The rules by the payments have none (`diia_no_payments`,
/// `diia_avg_pay_accruals_only` and the warning «вважаємо виконаною за нарахуваннями»), because no
/// case could make them fire. A change of the rule must bring its notices with their cases.
const _: () = assert!(
    matches!(decisions::AVG_PAY_RULE, decisions::AvgPayRule::Accruals),
    "AVG_PAY_RULE: the notices of the rules by the payments are not in the catalogue"
);

/// The accounts the step posts to: the expense of the surcharge, the taxes (64, 65: the accounts of
/// the cards of the taxes) and the ЄСВ expenses by the employee (23, 91–93).
const POSTS_TO: &[&str] = &[
    decisions::SURCHARGE_EXPENSE_ACCOUNT,
    module_sdk_ledger::core_catalogs::TAX_GROUP,
    module_sdk_ledger::acc::PRODUCTION.code(),
    module_sdk_ledger::acc::OVERHEADS.code(),
    module_sdk_ledger::acc::ADMINISTRATIVE_EXPENSES.code(),
    module_sdk_ledger::acc::SELLING_EXPENSES.code(),
    module_sdk_ledger::core_catalogs::INSURANCE_GROUP,
];

/// Closing step `payroll.diia_city_check`.
pub struct DiiaCityCheck;

impl ClosingStep for DiiaCityCheck {
    // 2: the ESV surcharge takes the values of R from the cost address of the original accrual.
    fn version(&self) -> u32 {
        2
    }
    /// The accounting of a legal entity (Закон № 996-XIV ст. 2 ч. 1): not applicable to a ФОП.
    fn legal_entity_only(&self) -> bool {
        true
    }

    fn code(&self) -> &str {
        crate::payroll::queries::diia::compliance::DIIA_CITY_CHECK
    }

    fn label(&self) -> &str {
        "Перевірка вимог Дія Сіті"
    }

    /// The step posts the ESV surcharge to the expense account of the employee, also 23 / 91. The
    /// ESV of production workers is a production cost of the month (НП(С)БО 16 п. 11–15), so the
    /// step runs before the cost calculation 32–40, and therefore before `payroll.check` (60) and
    /// the closing of 9x to 79 (70). It also runs before `fuel.check` (29, mod-fuel).
    fn order(&self) -> u32 {
        28
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    /// The accounts of ПДФО and ЄСВ are those of the cards of the taxes: the groups
    /// 64 / 65.
    fn posts_to(&self) -> &[&str] {
        POSTS_TO
    }

    /// The cards of the employees, the gig contracts and the accrual kinds
    /// ([`crate::payroll::queries::diia::cards`]).
    fn changed_cards(
        &self,
        history: &CardHistory<'_, '_>,
        org: &Id,
        period: Period,
    ) -> Result<ChangedCards> {
        cards::changed_cards(history, org, period)
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        clear_computed(cx, org, period)?;
        Self::assess(cx.read(), org, period)
    }
}

impl DiiaCityCheck {
    /// The result of the step for month `period`, computed from the books without writing anything:
    /// the [`COMPLIANCE`] and [`SURCHARGES`] records that it writes, the entries of the surcharges
    /// and the diagnostics. The step writes it on behalf of the closing. The preliminary assessment
    /// of a month before its closing (`payroll.diiaCityCompliance.preview`) shows it without the
    /// entries: one rule serves both, so the preview and the closing on the same books give the
    /// same figures to the kopeck. The step clears its earlier records of the month first. This
    /// function reads only the manual record of the month and the records of earlier months.
    pub(crate) fn assess(ctx: ReadCtx<'_>, org: &Id, period: Period) -> Result<StepOutcome> {
        month::assess(ctx, org, period)
    }
}

/// Why the step posts the surcharges of a month.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reason {
    /// The month does not comply (пп. 170.14¹.5 ПКУ, ч. 14¹ абз. 1 ст. 8 Закону № 2464-VI).
    Month,
    /// The transition period ended and January still has fewer than 9 specialists (абз. 2
    /// пп. 170.14¹.6, абз. 5 ч. 14¹).
    TransitionEnd,
    /// The month meets п. 2, 3 ч. 1 ст. 5 Закону № 1667-IX but is marked with the tax debt of п. 10
    /// ч. 2: only the ESV turns ordinary (ч. 14¹ абз. 1 ст. 8 Закону № 2464-VI), and the PDFO of 5
    /// % stands (пп. 170.14¹.5 ПКУ names only п. 2, 3 ч. 1).
    TaxDebt,
}

/// The start of the messages about the ESV surcharge of month `p`: either the requirements of п. 2,
/// 3 ч. 1 are not met, or the month only has the tax debt of п. 10 ч. 2 ст. 5.
fn esv_why(compliant: bool, p: Period) -> String {
    if compliant {
        format!(
            "За {} позначено податковий борг (п. 10 ч. 2 ст. 5 Закону № 1667-IX)",
            p.label_ua()
        )
    } else {
        format!("Вимоги Дія Сіті за {} не виконано", p.label_ua())
    }
}

/// The surcharges posted for one month.
#[derive(Default)]
struct Posted {
    pdfo: Amount,
    esv: Amount,
    /// Lines by person for the registers.
    persons: Vec<Value>,
}

/// The entries of the PDFO surcharge as the ledger writes them on `date`. The module posts Дт
/// [`decisions::SURCHARGE_EXPENSE_ACCOUNT`] Кт 641. Under the scheme «Класи 8 і 9» of the
/// accounting policy the core writes it on class 8 first, and the closing step writes it off at
/// once (Дт 84 Кт 641, Дт 899 Кт 84, Дт 949 Кт 899; Інструкція № 291, клас 8). So the diagnostic
/// names the account that the accountant finds in the ledger, not the one the module asked for.
fn surcharge_entries_text(
    ctx: &ReadCtx<'_>,
    chart: &Chart,
    org: &Id,
    date: Date,
) -> Result<String> {
    let dr = decisions::SURCHARGE_EXPENSE_ACCOUNT;
    // The account of the ПДФО settlements comes from its card.
    let pdfo = module_sdk_ledger::core_catalogs::require_tax_settlement(
        ctx,
        crate::payroll::registers::payroll_taxes::tax::PDFO_ITEM,
    )?
    .account()
    .to_string();
    if !module_sdk_ledger::costs::is_expense_by_element(dr, &pdfo)
        || !module_sdk_ledger::costs::cost_scheme(ctx, org, date)?.keeps_class8()
    {
        return Ok(format!("Дт {dr} Кт {pdfo}"));
    }
    let item = seeded(ctx, ExpenseItem::CODE, decisions::SURCHARGE_EXPENSE_ITEM)?;
    let element = ctx
        .catalog_item_opt(&item)?
        .map(|i| TypedRow::read(&i.data, ExpenseItemData::F.cost_element))
        .transpose()?
        .flatten()
        .map(|a| a.code().trim().to_string())
        .filter(|e| !e.is_empty());
    let class8 = module_sdk_ledger::costs::class8_account(chart, dr, &pdfo, element.as_deref())
        .into_account();
    Ok(
        if module_sdk_ledger::costs::class8_transit(ctx, org, date)? {
            let transit = module_sdk_ledger::costs::TRANSIT_ACCOUNT;
            format!(
                "Дт {class8} Кт {pdfo}, далі Дт {transit} Кт {class8} і Дт {dr} Кт {transit} — схема витрат «Класи 8 і 9»"
            )
        } else {
            format!("Дт {class8} Кт {pdfo}, далі Дт {dr} Кт {class8} — схема витрат «Класи 8 і 9»")
        },
    )
}

/// Computes the PDFO ([`pdfo_surcharges`]) and ESV ([`esv_surcharge`]) surcharges of month `m` and
/// posts them to `out`: Дт 949 Кт 641 and Дт 23/91/92/93 Кт 651. It posts the PDFO unless the month
/// only has the tax debt ([`Reason::TaxDebt`]), and the ESV when `esv` is set (the end of the
/// transition period does not add the ESV of a month whose own closing already brought it to the
/// ordinary one for the tax debt).
fn month_surcharges_post(
    ctx: &ReadCtx<'_>,
    chart: &Chart,
    org: &Id,
    m: Period,
    reason: Reason,
    esv: bool,
    out: &mut StepOutcome,
) -> Result<Posted> {
    let rates = Rates::of_month(ctx, org, m)?;
    let mut pdfo = pdfo_surcharges(ctx, org, m, &rates)?;
    if reason == Reason::TaxDebt {
        // The persons stay, because the ESV lines of Д1 go by them.
        for line in pdfo.values_mut() {
            line.2 = Amount::ZERO;
        }
    }
    let (esv_entries, esv_lines) = if esv {
        esv_surcharge(ctx, org, m, reason != Reason::TransitionEnd)?
    } else {
        Default::default()
    };
    let mut total = Amount::ZERO;
    let mut base_total = Amount::ZERO;
    let mut persons = Vec::new();
    for (key, (p, base, s)) in &pdfo {
        total += *s;
        base_total += *base;
        persons.push(json!({
            "employee": p.employee,
            "base": p.amount,
            "baseAfterPsp": base,
            "surcharge": s,
            // saturate: a person with no ESV line of the surcharge (no ESV on it) has an ESV
            // surcharge of 0.
            "esvSurcharge": esv_lines.get(key).map_or(Amount::ZERO, |l| l.0),
            "esvBase": esv_lines.get(key).map(|l| l.1),
        }));
    }
    let month = SurchargeMonth {
        ctx,
        chart,
        m,
        reason,
    };
    if total.is_positive() {
        month.post_pdfo(&rates, total, base_total, out)?;
    }
    Ok(Posted {
        pdfo: total,
        esv: month.post_esv(&esv_entries, out)?,
        persons,
    })
}

/// The month whose surcharges are posted, and why.
struct SurchargeMonth<'a, 'r> {
    ctx: &'a ReadCtx<'r>,
    chart: &'a Chart,
    m: Period,
    reason: Reason,
}

impl SurchargeMonth<'_, '_> {
    /// Posts the PDFO surcharge `total` (Дт 949 Кт 641), charged on the preferential income
    /// `base_total` after the social tax benefit.
    fn post_pdfo(
        &self,
        rates: &Rates,
        total: Amount,
        base_total: Amount,
        out: &mut StepOutcome,
    ) -> Result<()> {
        let (ctx, chart, m) = (self.ctx, self.chart, self.m);
        // saturate: a rate not set for the regime: the general rate of PDFO
        let diia_rate = rates.diia_pdfo_rate.unwrap_or(rates.pdfo_rate);
        let item = seeded(ctx, ExpenseItem::CODE, decisions::SURCHARGE_EXPENSE_ITEM)?;
        // The item «ПДФО» of the catalog «Податки» and the account of its settlements (its card).
        let pdfo = module_sdk_ledger::core_catalogs::require_tax_settlement(
            ctx,
            crate::payroll::registers::payroll_taxes::tax::PDFO_ITEM,
        )?;
        let tax = pdfo.id();
        let why = match self.reason {
            Reason::Month | Reason::TaxDebt => "пп. 170.14¹.5 ПКУ",
            Reason::TransitionEnd => {
                "перехідний період закінчився, а в січні вимогу щодо 9 спеціалістів і далі не виконано (абз. 2 пп. 170.14¹.6 ПКУ)"
            }
        };
        out.movements.entry(entry(
            chart,
            decisions::SURCHARGE_EXPENSE_ACCOUNT,
            &SubValues {
                expense_item: Some(item),
                ..Default::default()
            },
            pdfo.account(),
            &SubValues {
                tax: Some(tax),
                ..Default::default()
            },
            total,
            format!(
                "Донарахування ПДФО (Дія Сіті) за {}: {} % з пільгових доходів спеціалістів після ПСП {} грн за вирахуванням утриманих {} % за рахунок резидента ({why})",
                m.label_ua(),
                format::decimal(rates.pdfo_rate.value(), 0, 4),
                fmt_amount(base_total),
                format::decimal(diia_rate.value(), 0, 4),
            ),
        )?);
        Ok(())
    }

    /// Posts the ESV surcharge by the places of the accruals (Дт 23/91/92/93 Кт 651) and returns
    /// its total.
    fn post_esv(&self, entries: &EsvEntries, out: &mut StepOutcome) -> Result<Amount> {
        let (ctx, chart, m) = (self.ctx, self.chart, self.m);
        // The ESV of the month follows the ordinary rules (ч. 14¹ абз. 1, ч. 5, 13 ст. 8 Закону
        // № 2464-VI; a provisional decision).
        let esv_item = seeded(ctx, ExpenseItem::CODE, "esv")?;
        let esv = module_sdk_ledger::core_catalogs::require_tax_settlement(
            ctx,
            crate::payroll::registers::payroll_taxes::tax::ESV_ITEM,
        )?;
        let tax_esv = esv.id();
        let mut esv_total = Amount::ZERO;
        // The surcharge goes to the accounts and cost objects of the original accrual (the division and
        // the values of R of the place).
        for (place, amount) in entries {
            esv_total += *amount;
            out.movements.entry(entry(
                chart,
                &place.account,
                &SubValues {
                    expense_item: Some(esv_item),
                    division: place.division,
                    dims: place.dims.clone(),
                    ..Default::default()
                },
                esv.account(),
                &SubValues {
                    tax: Some(tax_esv),
                    ..Default::default()
                },
                *amount,
                match self.reason {
                    Reason::Month => format!(
                        "{} ЄСВ (Дія Сіті) за {}: вимоги не виконано — ЄСВ за ч. 5 ст. 8 замість мінімального внеску (ч. 14¹, ч. 5 ст. 8 Закону № 2464-VI)",
                        if amount.is_negative() { "Сторно" } else { "Донарахування" },
                        m.label_ua()
                    ),
                    Reason::TaxDebt => format!(
                        "{} ЄСВ (Дія Сіті) за {}: податковий борг понад 10 мінімальних заробітних плат довше 30 днів (п. 10 ч. 2 ст. 5 Закону № 1667-IX) — ЄСВ за ч. 5 ст. 8 замість мінімального внеску (ч. 14¹, ч. 5 ст. 8 Закону № 2464-VI)",
                        if amount.is_negative() { "Сторно" } else { "Донарахування" },
                        m.label_ua()
                    ),
                    Reason::TransitionEnd => format!(
                        "Донарахування ЄСВ (Дія Сіті) за {}: перехідний період закінчився, а в січні вимогу щодо 9 спеціалістів і далі не виконано — ЄСВ з фактичної бази за вирахуванням сплаченого (абз. 5 ч. 14¹ ст. 8 Закону № 2464-VI)",
                        m.label_ua()
                    ),
                },
            )?);
        }
        Ok(esv_total)
    }
}

/// The two requirements of a month the end of the transition period looks at:
/// the average pay of 1 200 € and the 9 specialists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Met {
    avg_pay: bool,
    headcount: bool,
}

/// Of the last three months of the transition period (October–December of `dec`'s year), those that
/// met the requirement of 1 200 € but not that of 9 specialists (a month that failed 1 200 € got
/// its surcharge from its own closing). `dec_flags` holds the flags of December while it is being
/// closed.
fn transition_failed_months(
    ctx: &ReadCtx<'_>,
    org: &Id,
    dec: Period,
    dec_flags: Option<Met>,
) -> Result<Vec<Period>> {
    let mut out = Vec::new();
    for m in [dec.prev().prev(), dec.prev(), dec] {
        let met = match dec_flags {
            Some(f) if m == dec => f,
            _ => month_flags(ctx, org, m)?,
        };
        if met.avg_pay && !met.headcount {
            out.push(m);
        }
    }
    Ok(out)
}

/// December is the last month of the transition period. There is no surcharge yet, because whether
/// the resident «продовжує не відповідати» is known only after 31 December. A warning names the
/// months that the closing of January will surcharge if the requirement of 9 specialists is not met
/// then.
fn transition_end_warning(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    december: Met,
    out: &mut StepOutcome,
) -> Result<()> {
    let months = transition_failed_months(ctx, org, period, Some(december))?;
    if months.is_empty() {
        return Ok(());
    }
    out.diagnostics.push(
        Notice::new(
            N::DiiaTransitionEnd,
            format!(
                "Перехідний період закінчується {}, а вимогу щодо кількості спеціалістів не виконано за {}: якщо й за {} середньооблікова кількість буде менша за 9, закриття січня донарахує ПДФО і ЄСВ за ці місяці",
                module_sdk_ledger::kernel::format_date_ua(period.last_day()),
                months.iter().map(|p| p.label_ua()).collect::<Vec<_>>().join(", "),
                period.next().label_ua()
            ),
        )
        .cause("Абз. 2 пп. 170.14¹.6 ПКУ, абз. 5 ч. 14¹ ст. 8 Закону № 2464-VI: донараховує резидент, який «після настання терміну … продовжує не відповідати» вимозі щодо 9 спеціалістів, — стан перевіряється після 31 грудня, у січні")
        .into(),
    );
    Ok(())
}

/// January after the transition period. If the resident still does not meet the requirement of 9
/// specialists (`headcount_ok` of January), posts the surcharges of the months among the last three
/// of the transition period that did not meet it: Дт 949 Кт 641 and Дт 23/91/92/93 Кт 651, dated by
/// the closing of January. Returns the totals and the lines by month.
fn transition_followup(
    ctx: &ReadCtx<'_>,
    chart: &Chart,
    org: &Id,
    period: Period,
    headcount_ok: bool,
    out: &mut StepOutcome,
) -> Result<(Amount, Amount, Vec<Value>)> {
    let dec = period.prev();
    let months = transition_failed_months(ctx, org, dec, None)?;
    let (mut tr_pdfo, mut tr_esv) = (Amount::ZERO, Amount::ZERO);
    let mut tr_months = Vec::new();
    if months.is_empty() {
        return Ok((tr_pdfo, tr_esv, tr_months));
    }
    let labels = months
        .iter()
        .map(|p| p.label_ua())
        .collect::<Vec<_>>()
        .join(", ");
    if headcount_ok {
        out.diagnostics.push(
            Notice::new(
                N::DiiaTransitionMet,
                format!(
                    "Перехідний період закінчився {}; за {} вимогу щодо кількості спеціалістів виконано — донарахувань за {labels} немає",
                    module_sdk_ledger::kernel::format_date_ua(dec.last_day()),
                    period.label_ua()
                ),
            )
            .cause("Абз. 2 пп. 170.14¹.6 ПКУ, абз. 5 ч. 14¹ ст. 8 Закону № 2464-VI: донараховує лише резидент, який після закінчення перехідного періоду «продовжує не відповідати» вимозі")
            .into(),
        );
        return Ok((tr_pdfo, tr_esv, tr_months));
    }
    for m in months {
        // A month marked with the tax debt was brought to the ordinary ESV by its own closing, so
        // there is no minimum contribution «сплачений … за такі звітні періоди».
        let esv = !has_tax_debt(ctx, org, m)?;
        let s = month_surcharges_post(ctx, chart, org, m, Reason::TransitionEnd, esv, out)?;
        if s.pdfo.is_zero() && s.esv.is_zero() {
            continue;
        }
        tr_pdfo += s.pdfo;
        tr_esv += s.esv;
        tr_months.push(json!({"period": m, "surcharge": s.pdfo, "esvSurcharge": s.esv}));
    }
    if !tr_months.is_empty() {
        out.diagnostics.push(
            Notice::new(
                N::DiiaTransitionSurcharge,
                format!(
                    "Перехідний період закінчився {}, а за {} вимогу щодо кількості спеціалістів і далі не виконано: донараховано ПДФО {} грн ({}) і ЄСВ {} грн за місяці невідповідності {labels}",
                    module_sdk_ledger::kernel::format_date_ua(dec.last_day()),
                    period.label_ua(),
                    fmt_amount(tr_pdfo),
                    surcharge_entries_text(ctx, chart, org, period.last_day())?,
                    fmt_amount(tr_esv)
                ),
            )
            .cause("Абз. 2 пп. 170.14¹.6 ПКУ, абз. 5 ч. 14¹ ст. 8 Закону № 2464-VI: резидент за ч. 3 ст. 5 Закону № 1667-IX, який після 31 грудня наступного року «продовжує не відповідати» вимозі щодо 9 спеціалістів, за свій рахунок донараховує ПДФО 18 % і ЄСВ 22 % за місяці невідповідності в межах останніх трьох місяців, за вирахуванням сплаченого; обов'язок виникає в січні; уточнюючі розрахунки J0500111 за жовтень–грудень програма не формує")
            .into(),
        );
    }
    Ok((tr_pdfo, tr_esv, tr_months))
}

/// The flags `(avgPayOk, headcountOk)` of an earlier month: from its record of
/// `payroll.diia_city_compliance` (manual or computed by the closing), or computed now if there is
/// none. A month without a known average (no rate, no payment) counts as meeting the requirement of
/// 1 200 €.
fn month_flags(ctx: &ReadCtx<'_>, org: &Id, m: Period) -> Result<Met> {
    if let Some(r) = ctx
        .slice_last(COMPLIANCE, Some(org), m.first_day(), &[])?
        .filter(|r| r.period == m.first_day())
    {
        let flag = |k: &str| compliance_mark(&r.value, k);
        return Ok(Met {
            avg_pay: flag("avgPayOk")?.is_none_or(|b| b),
            headcount: flag("headcountOk")?.is_none_or(|b| b),
        });
    }
    if !month_regime(ctx, org, m)?.is_some_and(|r| r.preferential) {
        return Ok(Met {
            avg_pay: true,
            headcount: true,
        });
    }
    let c = month_compliance(ctx, org, m)?;
    Ok(Met {
        avg_pay: c.avg_pay_ok.is_none_or(|b| b),
        headcount: c.headcount_ok,
    })
}
