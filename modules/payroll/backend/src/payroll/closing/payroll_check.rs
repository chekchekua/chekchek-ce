//! Closing step `payroll.check` (order 60): checks that the month's payroll is complete and
//! consistent. The step writes no movements, only diagnostics.

use module_sdk_ledger::acc;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldId, TypedRow};

use crate::payroll::documents::payroll_accrual::model::{PayrollAccrualTotals, TaxLine};
use crate::payroll::reports::common::{account_param, no_params};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::report::std_params;
use module_sdk_ledger::{Gate, RuleScope};

use crate::payroll::rules::notices::{PayrollClosingNotice, PayrollNotice};

use crate::domain::text::fmt_amount;
use crate::hr::Employee;
use crate::hr::TIMESHEET_DOC;
use crate::hr::{Timeline, doc_types};
use crate::payroll::calc::retro::is_piece_month;
use crate::payroll::calc::salary::{month_due, typed_amount};
use crate::payroll::calc::{ACCRUAL_DOC, Env, PayrollDocs, T_TAXES};
use crate::payroll::documents::interim::ADVANCE_DOC;
use crate::payroll::documents::payroll_accrual::PFU_CODE;
use crate::payroll::documents::salary_payment::PAYMENT_DOC;
use crate::payroll::registers::payroll_settlements::NO_OVERPAYMENT;
use crate::payroll::rules::{
    advance_over_debt, benefit_month, coverage, disabled_share, esv_bounds, fee_of_disabled,
    former_rules, late_documents, min_wage, premiums, psp, recompute, uncompared_allowances,
};

/// The rules of the registry the step reports for its month.
const STEP_RULES: &[&str] = &[
    NO_OVERPAYMENT,
    coverage::MONTH_ACCRUED_CODE,
    recompute::TAXES_UP_TO_DATE_CODE,
    coverage::ABSENCES_ACCRUED_CODE,
    esv_bounds::ESV_MINIMUM_CODE,
    psp::PSP_CONDITIONS_CODE,
    min_wage::MIN_WAGE_FLOOR_CODE,
    fee_of_disabled::FEE_OF_DISABLED,
    crate::hr::HIRE_NOTICE_SUBMITTED,
    crate::payroll::rules::taxes_paid::PAYOUT_TAXES_PAID_CODE,
];

pub struct PayrollCheck;

fn far_future() -> MomentBound {
    MomentBound::end_of_day(dates::OPEN_END)
}

/// Why the pay of a month differs from the pay due for it: a sum of the salary typed by hand when
/// what it has `above` the calculated one (negative: below) explains the whole difference, else the
/// documents that changed after the calculation.
fn outdated_cause(above: Amount, due: Amount, accrued: Amount) -> String {
    const CHANGED: &str =
        "Після розрахунку зарплати змінилися накази, звільнення, табель, відпустки або лікарняні";
    let over = accrued - due;
    let typed = if over.is_positive() {
        over <= above
    } else {
        above <= over
    };
    if !typed {
        return if above.is_positive() && over.is_positive() {
            format!(
                "{CHANGED}. Крім того, суму окладу введено вручну, на {} більшу за розрахункову: її зарплата наступного місяця не зменшує, решту різниці — перерахує",
                fmt_amount(above)
            )
        } else {
            CHANGED.to_string()
        };
    }
    if over.is_positive() {
        "Суму окладу в «Нарахуванні зарплати» введено вручну, більшу за розрахункову. Зарплату наступного місяця програма на різницю не зменшує".to_string()
    } else {
        "Суму окладу в «Нарахуванні зарплати» введено вручну, меншу за розрахункову. Різницю донарахує зарплата наступного місяця".to_string()
    }
}

impl PayrollCheck {
    fn drafts(ctx: &ReadCtx<'_>, org: &Id, p: Period, out: &mut StepOutcome) -> Result<()> {
        let docs = ctx.all_documents(&DocFilter {
            org: Some(*org),
            types: Some(
                [
                    ACCRUAL_DOC,
                    PAYMENT_DOC,
                    doc_types::HIRE,
                    doc_types::TRANSFER,
                    doc_types::DISMISSAL,
                    doc_types::VACATION_COMPENSATION,
                    doc_types::VACATION,
                    doc_types::SICK_LEAVE,
                    ADVANCE_DOC,
                    TIMESHEET_DOC,
                ]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            ),
            from: Some(p.first_day()),
            to: Some(p.last_day()),
            status: Some(DocStatus::Draft),
            include_deleted: Some(false),
            ascending: true,
            ..Default::default()
        })?;
        for d in docs {
            // saturate: a document without a title shows an empty one
            let title = ctx.document_title(&d.id)?.unwrap_or_default();
            out.diagnostics.push(
                Notice::new(
                    PayrollClosingNotice::PayrollDraft,
                    format!("Документ «{title}» не проведено"),
                )
                .cause(
                    "Кадрові та зарплатні документи впливають на розрахунок лише після проведення",
                )
                .link(Link::Document { id: d.id })
                .into(),
            );
        }
        Ok(())
    }

    /// Salary + top-up due for a month under the current personnel data vs. accrued by all
    /// posted payroll documents (including recalculations in later months).
    fn check_salary(
        env: &Env<'_>,
        emp: &Employee,
        tl: &Timeline,
        p: Period,
        docs: &PayrollDocs,
        out: &mut StepOutcome,
    ) -> Result<()> {
        // Reads only the accruals of the program's months (by design, the initial data are not a
        // movement), by the key of the employee.
        let facts = crate::payroll::registers::payroll_accruals::employee_accrual_facts(
            env.ctx,
            &env.org,
            emp.reference(),
            far_future(),
            None,
        )?;
        let m = month_due(env, emp, tl, p, &facts, docs)?;
        // The pay of a piece worker follows the orders, so his top-up is not compared with the
        // salary, the same as in the recalculation of the past months.
        if !m.has_salary && is_piece_month(env, &facts, p) {
            return Ok(());
        }
        let (due, accrued) = (m.due(), m.accrued);
        if due != accrued {
            let above = typed_amount::above_calculated(env, docs, &emp.id, p)?;
            out.diagnostics.push(
                Notice::new(
                    PayrollClosingNotice::PayrollOutdated,
                    format!(
                        "{}: оплата за {} не відповідає кадровим даним — належить {}, нараховано {}",
                        emp.name,
                        p.label_ua(),
                        fmt_amount(due),
                        fmt_amount(accrued)
                    ),
                )
                .cause(outdated_cause(above, due, accrued))
                .link(Link::Catalog {
                    catalog_type: "employee".into(),
                    id: emp.id,
                })
                .into(),
            );
        }
        Ok(())
    }
}

impl ClosingStep for PayrollCheck {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        "payroll.check"
    }

    fn label(&self) -> &str {
        "Перевірка зарплати"
    }

    fn order(&self) -> u32 {
        60
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let mut out = Self::check(&cx.read(), org, period)?;
        // The rules of the registry that the step asks for the month (one check, the code of the
        // diagnostic is the code of the rule): the settlements are not overpaid at the end of the
        // month; the payroll of the month is accrued, its taxes are current, and the absences are
        // accrued; the minimum ESV base, the social tax benefit and the minimum wage.
        let rules = cx.check_rules(org, period, &RuleScope::rules(STEP_RULES), Gate::Close)?;
        if !rules.is_empty() {
            out.skipped = false;
            out.diagnostics.extend(rules);
        }
        Ok(out)
    }
}

impl PayrollCheck {
    /// The completeness and the consistency of the payroll of the month.
    fn check(ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let ctx = *ctx;
        let mut out = StepOutcome::default();
        let env = Env::load(&ctx, *org)?;
        let employees = Employee::list(&ctx, org)?;
        let mut employed = Vec::new();
        for emp in employees {
            let tl = Timeline::load(&ctx, org, &emp)?;
            if tl.employed_any(period.first_day(), period.last_day()) {
                employed.push((emp, tl));
            }
        }
        let docs = PayrollDocs::load(&ctx, org, None)?;
        env.keep_whole_days(&docs);
        // saturate: a month without posted payroll documents has none
        let posted = docs.by_period.get(&period).cloned().unwrap_or_default();
        Self::drafts(&ctx, org, period, &mut out)?;
        out.diagnostics.extend(crate::hr::collect_diagnostics(
            &ctx,
            org,
            period,
            &|doc, end| {
                // A document paid by an average counts as paid in full if every lot of it is
                // settled.
                Ok(
                    crate::payroll::reports::stat::arrears::lots_at(&ctx, org, end)?
                        .iter()
                        .filter(|l| l.doc == Some(*doc))
                        .all(|l| l.debt.is_zero()),
                )
            },
        )?);
        out.diagnostics
            .extend(fee_of_disabled::notice_of_earlier(&ctx, org, period)?.map(Into::into));
        out.diagnostics
            .extend(advance_over_debt::notice_of_earlier(&ctx, org, period)?.map(Into::into));
        out.diagnostics.extend(
            former_rules::notices(&env, &docs, period)?
                .into_iter()
                .map(Into::into),
        );
        out.diagnostics
            .extend(uncompared_allowances::notice(&env, &docs, period)?.map(Into::into));
        out.diagnostics.extend(
            benefit_month::closing_notices(&ctx, org, period)?
                .into_iter()
                .map(Into::into),
        );
        out.diagnostics.extend(
            late_documents::contractor_bonus_notices(&env, period)?
                .into_iter()
                .map(Into::into),
        );
        out.diagnostics.extend(
            premiums::untaxed(&ctx, org, period)?
                .into_iter()
                .map(Into::into),
        );
        if employed.is_empty() && posted.is_empty() {
            if out.diagnostics.is_empty() {
                out.skipped = true;
            }
            return Ok(out);
        }
        // A month with employees and without a posted payroll: `payroll.month_accrued`.
        let Some(doc_id) = posted.first().copied() else {
            return Ok(out);
        };
        let doc = ctx.document(&doc_id)?;
        // The taxes of the document are current: `payroll.taxes_up_to_date`; the absences of the
        // month are accrued: `payroll.absences_accrued`. The salary of every employee under the
        // current personnel data: the idle time and the dismissals entered after the payroll of
        // their month say why the pay differs and what to decide.
        let (late, idle) = late_documents::closing_notices(&env, period)?;
        for (emp, tl) in &employed {
            if !idle.contains(&emp.id) {
                Self::check_salary(&env, emp, tl, period, &docs, &mut out)?;
            }
        }
        out.diagnostics.extend(late.into_iter().map(Into::into));
        out.diagnostics
            .extend(disabled_share::notice(&ctx, org, period)?.map(Into::into));
        cpi_missing(&env, period, &mut out)?;
        summary(org, period, &doc, &mut out)?;
        pfu_receivable(&ctx, org, period, &mut out)?;
        without_base(&ctx, org, period, &employed, &mut out)?;
        Ok(out)
    }
}

/// The CPI the indexation of the month needs and does not have.
fn cpi_missing(env: &Env<'_>, period: Period, out: &mut StepOutcome) -> Result<()> {
    // The CPI needed by the indexation (published by Держстат in the next month) must be
    // entered.
    for (emp, missing) in crate::payroll::calc::indexation::missing_cpi(env, period)? {
        out.diagnostics.push(
                Notice::new(
                    PayrollClosingNotice::IndexationCpiMissing,
                    format!(
                        "{}: немає індексу споживчих цін за {} — індексацію за {} пораховано без нього",
                        emp.name,
                        missing.label_ua(),
                        period.label_ua()
                    ),
                )
                .cause("Ряд ІСЦ (норма «Індекс споживчих цін за місяць») не містить місяця, потрібного для коефіцієнта індексації")
                .link(Link::Catalog {
                    catalog_type: "employee".into(),
                    id: emp.id,
                })
                .into(),
            );
    }
    Ok(())
}

/// The sums of the month: the monthly payroll and the separate accrual documents.
fn summary(org: &Id, period: Period, doc: &Document, out: &mut StepOutcome) -> Result<()> {
    // summary: the monthly payroll and the separate accrual documents of the month
    let (tot, tf) = (PayrollAccrualTotals::F, TaxLine::F);
    let amount = |r: &Row, f: FieldId<Amount>| -> Result<Amount> {
        // saturate: an amount field that is not entered is 0.
        Ok(r.read(f)?.unwrap_or(Amount::ZERO))
    };
    let accrued = amount(&doc.totals, tot.accrued.any())?
        + doc
            .rows(T_TAXES)
            .iter()
            .map(|t| amount(t, tf.other_accrued.any()))
            .sum::<Result<Amount>>()?;
    let mut pdfo = amount(&doc.totals, tot.pdfo.any())?;
    let mut ml = amount(&doc.totals, tot.military_levy.any())?;
    for t in doc.rows(T_TAXES) {
        pdfo += amount(t, tf.other_pdfo.any())?;
        ml += amount(t, tf.other_military_levy.any())?;
    }
    let esv = amount(&doc.totals, tot.esv.any())?;
    out.diagnostics.push(
        Notice::new(
            PayrollClosingNotice::PayrollSummary,
            format!(
                "Нараховано {} грн; ПДФО {} грн, військовий збір {} грн, ЄСВ {} грн",
                fmt_amount(accrued),
                fmt_amount(pdfo),
                fmt_amount(ml),
                fmt_amount(esv)
            ),
        )
        .link(Link::Report {
            code: "payroll.sheet".into(),
            params: std_params(org, period.first_day(), period.last_day(), no_params()),
        })
        .into(),
    );
    Ok(())
}

/// What the Fund still owes (378).
fn pfu_receivable(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    out: &mut StepOutcome,
) -> Result<()> {
    if let Some(pfu) = ctx.catalog_by_code("counterparty", PFU_CODE)? {
        let claim = ctx.account_net(
            org,
            &AccountQuery::new(acc::STATE_FUNDS_RECEIVABLE.code()).sub(0, pfu.id),
            MomentBound::end_of_day(period.last_day()),
        )?;
        if claim.is_positive() {
            out.diagnostics.push(
                    Notice::new(
                        PayrollClosingNotice::PfuReceivable,
                        format!(
                            "Дебетове сальдо розрахунків з ПФУ (рахунок 378): {}",
                            fmt_amount(claim)
                        ),
                    )
                    // The Fund finances the insurer within 3 working days of its заява-розрахунок
                    // (ст. 26 Закону № 1105-XIV), so a balance on 378 is sick pay from the 6th day
                    // and maternity benefit that is accrued but not yet financed.
                    .cause("Лікарняні з 6-го дня і декретні нараховано коштом ПФУ (Дт 378 Кт 663), а коштів від ПФУ ще не отримано: ПФУ фінансує страхувальника протягом 3 робочих днів після надходження заяви-розрахунку (ст. 26 Закону № 1105-XIV)")
                    .link(Link::Report {
                        code: "account_card".into(),
                        params: std_params(
                            org,
                            period.first_day(),
                            period.last_day(),
                            account_param(acc::STATE_FUNDS_RECEIVABLE.code()),
                        ),
                    })
                    .into(),
                );
        }
    }
    Ok(())
}

/// The employees whose indexation has no base month.
fn without_base(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    employed: &[(Employee, Timeline)],
    out: &mut StepOutcome,
) -> Result<()> {
    // Without a base month (the card, the document `payroll.indexation_base` or the month of
    // the budget law) the indexation cannot be calculated (ч. 1 ст. 4 Закону № 1282-XII). The
    // message appears only for a month whose wages are indexed at all, by the same answer the
    // calculation takes (`indexation_applies`: not a Дія Сіті resident that does not index, and
    // not a month of a suspension).
    let without_base: Vec<String> =
        if crate::payroll::calc::indexation::indexation_applies(ctx, org, period)? {
            employed
                .iter()
                .filter(|(e, _)| !e.employment.is_contractor())
                .map(|(e, _)| {
                    crate::payroll::calc::indexation::base_month(ctx, org, e, period)
                        .map(|b| (e, b))
                })
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .filter(|(_, b)| b.is_none())
                .map(|(e, _)| e.name.clone())
                .collect()
        } else {
            Vec::new()
        };
    if !without_base.is_empty() {
        out.diagnostics.push(
                Notice::new(
                    PayrollNotice::IndexationBaseMissing,
                    format!(
                        "Індексацію за {} не нараховано: не встановлено базовий місяць — {}",
                        period.label_ua(),
                        without_base.join(", ")
                    ),
                )
                .cause("Немає базового місяця в картці працівника, документа «Встановлення базового місяця індексації» і базового місяця, установленого законом про бюджет (норма «Базовий місяць індексації (обнулення)»)")
                .into(),
            );
    }
    Ok(())
}
