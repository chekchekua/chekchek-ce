//! Document `payroll.accrual` («Нарахування зарплати»): accrues a month's pay for all employees,
//! with taxes and contributions.
//!
//! Postings:
//! * accrual: Dt the employee's expense account (23/91/92/93, item «Заробітна плата») or the kind's
//!   debit account (378 for the PFU part of sick leave) — Ct 661/663;
//! * ESV: Dt expense account (item «ЄСВ») — Ct 651;
//! * PDFO: Dt 661/663 — Ct 641; military levy: Dt 661/663 — Ct 642 (split by the income on each
//!   settlement account).
//!
//! Registers: `payroll.accruals` (each row), `payroll.taxes` (PSP, PDFO, military levy for the
//! month; ESV by months of action), `payroll.deductions` and `accountable` (the deductions of
//! [`crate::payroll::calc::deductions::post`]).
//!
//! The separate accrual documents of the month (vacation pay, compensation of unused vacation,
//! first-half salary, see [`crate::payroll::documents::interim`]) are not accrued again: their
//! income counts toward the month's PSP, PDFO and military levy (minus what they withheld), and
//! their ESV is charged here by months of action.

mod books;
pub mod model;
mod post;
pub mod print {
    pub mod payroll_sheet;
}

use crate::payroll::rules::notices::PayrollDocNotice as N;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::notice::PlatformNotice;
use module_sdk_ledger::prelude::*;

use module_sdk_ledger::typed::{AnyDocRef, DocDraft, DocInvariants, TypedRow};

use model::{
    ACCRUALS, AccrualLine, PayrollAccrualHeader, PayrollAccrualTables, PayrollAccrualTotals, TAXES,
    TaxLine,
};

use books::MonthWarnings;

use crate::hr::Employee;
use crate::payroll::calc::salary::typed_amount;
use crate::payroll::calc::{
    self, ACCRUAL_DOC, Env, RulesOf, T_ACCRUALS, T_ESV, T_TAXES, doc_period,
};
use crate::payroll::model::catalogs::accrual_kind::Method;
use crate::queries::page::document_heads_whole;

module_sdk_ledger::document_kind!(
    /// «Нарахування зарплати».
    pub PayrollAccrual = crate::payroll::calc::ACCRUAL_DOC
);
module_sdk_ledger::typed_document!(
    PayrollAccrual => header = PayrollAccrualHeader, tables = PayrollAccrualTables, totals = PayrollAccrualTotals
);

pub struct PayrollAccrualType;

/// Counterparty «Пенсійний фонд України» used on account 378.
pub const PFU_CODE: &str = "pfu";

/// The form's «Заповнити» (`payroll.payrollAccrual.fill`), also used by «Нарахування за першу
/// половину місяця». On a posted document it recalculates in place, as in BAS: saving the document
/// reposts it.
pub const FILL: &str = "payroll.payrollAccrual.fill";

impl DocumentType for PayrollAccrualType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            ACCRUAL_DOC,
            "Нарахування зарплати",
            "Нарахування зарплати",
        )
.total_labels(&[("accrued", "Нараховано"), ("firstHalf", "Зараховано за першу половину місяця"), ("psp", "ПСП"), ("pdfo", "ПДФО"), ("militaryLevy", "Військовий збір"), ("esv", "ЄСВ"), ("toPay", "До виплати")])
.total_duplicate("total", "Усього", "accrued").moves(&["payroll.accruals", "payroll.taxes", "payroll.deductions", "payroll.settlements", "accountable"])
        .number_prefix("НЗ-")
        // There is a row per person of the staff, and the posting computes the taxes of each. With
        // a staff of ≈ 200 people this is over the budget of a click and within that of a heavy
        // document.
        .heavy_posting()
        .printable()
        .totals_of::<PayrollAccrualTotals>()
        .command(
            DocumentCommand::new(FILL, "Заповнити")
                .hint("Нарахування місяця за кадровими наказами, табелем і видами нарахувань, як обробка «Розрахувати зарплату»; рядки, введені вручну, лишаються. У проведеному документі це перерахунок: документ перепроводиться, коли ви його запишете")
                .needs(&[PayrollAccrualHeader::F.period.name()]),
        )
        .header_of::<PayrollAccrualHeader>()
        .tables_of::<PayrollAccrualTables>()
    }

    fn new_draft(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        _based_on: Option<&Document>,
    ) -> Result<()> {
        // The document has the last day of the month asked for (`doc.new {date}`), else of today's.
        // The rule of «Місяць нарахування» gives the month: a value written here would count as one
        // set by hand and would not follow the date.
        doc.date = Period::of(doc.date).last_day();
        Ok(())
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        calc::recompute(ctx, doc)
    }

    /// «Заповнити» sets the accruals; the recalculation keeps them.
    fn filled_tables(&self) -> &'static [module_sdk_ledger::document::fill::FilledTable] {
        &[crate::payroll::calc::fill::ACCRUALS_FILLED]
    }

    fn fill_command(&self) -> Option<&'static str> {
        Some(crate::payroll::documents::payroll_accrual::FILL)
    }

    fn fill_check(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &Document,
    ) -> Result<()> {
        no_other_payroll(ctx, doc)?;
        crate::payroll::calc::fill::fill_check(ctx, doc, false)
    }

    fn fill_press_refusals(&self) -> &'static [&'static str] {
        crate::payroll::calc::fill::PRESS_REFUSALS
    }

    fn explain_filled(&self, ctx: &ReadCtx<'_>, doc: &Document) -> Result<()> {
        crate::payroll::explain::salary::explain_filled(ctx, doc)
    }

    /// The amount of a salary row typed by hand stays ([`typed_amount`]).
    fn fields_changed(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        changed: &[String],
    ) -> Result<()> {
        typed_amount::follow_changes(ctx, doc, changed)
    }

    /// Warns of the salary amounts typed by hand ([`typed_amount::notices`]), in the form and at
    /// posting, and if the month of the accrual and the date of the document disagree. The warnings that
    /// read the books are in [`DocumentType::check_books`]: the annual Дія Сіті limit of 240 000 €
    /// for a specialist (ПКУ пп. 170.14¹.3: a warning from the month of the excess, the rate stays
    /// 5 %); the indexation of an employee taken over from the previous program without their base
    /// month, for whom the month of the budget law is assumed (п. 5 Порядку № 1078).
    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        let Some(p) = doc_period(doc)? else {
            return Ok(());
        };
        if phase != Phase::Withdraw && typed_amount::has_typed(doc)? {
            out.notices(typed_amount::notices(&Env::load(ctx, doc.org)?, doc, p)?);
        }
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        // The date and the month disagree: «Заповнити» accrues the month, not the date.
        if !p.contains(doc.date) {
            out.notice(Notice::on(N::AccrualMonthOtherDate, FieldError::new(
                "period",
                format!(
                    "Місяць нарахування — {}, а дата документа {} — в іншому місяці: «Заповнити» нарахує зарплату за {}. Перевірте «Місяць нарахування» (записати документ можна лише з датою в цьому місяці)",
                    p.label_ua(),
                    module_sdk_ledger::kernel::format_date_ua(doc.date),
                    p.label_ua()
                ),
            )));
        }
        Ok(())
    }

    /// Posting rejects an accrual whose stored taxes and ESV are behind the current state
    /// ([`taxes_stale`]). The form warns with the kept verdict of the document, judged once per
    /// saved version and state of the data it reads.
    fn judges(&self) -> bool {
        true
    }

    /// [`STALE_TAXES`] if the stored taxes of the accrual differ from what its rows give now. This
    /// is the rule of the posting invariants, applied to one load of the organization's data.
    fn judge(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
    ) -> Result<module_sdk_ledger::DocJudgement> {
        let Some(p) = doc_period(doc)? else {
            return Ok(module_sdk_ledger::DocJudgement::default());
        };
        let env = Env::load(ctx, doc.org)?;
        Ok(module_sdk_ledger::DocJudgement {
            posting_refusal: taxes_stale(&env, doc, p)?.then(|| STALE_TAXES.to_string()),
            stale_calculation: stale_totals(ctx, doc)?
                .map(|text| Notice::new(PlatformNotice::CalculationStale, text).into_field_error()),
            detail: None,
        })
    }

    /// Warnings that read the books, the employees' history and other documents (warnings of the
    /// posting, not of the form): the assumed base months of the indexation, a combined job without
    /// the certificate, the CPI of a delayed payment, the storno of the vacation pay, work on a day
    /// off that the timesheet does not confirm, the Chornobyl leave, the annual limit of Дія Сіті.
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Commit || !out.shows_warnings() {
            return Ok(());
        }
        let Some(p) = doc_period(doc)? else {
            return Ok(());
        };
        MonthWarnings::read(ctx, doc, p, out)?.collect()
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        post::post(ctx, doc)
    }
}

/// Why an accrual is not posted while its stored taxes do not match the current state
/// ([`taxes_stale`]). Posting rejects it with this text, and the form of the stored document warns
/// with it through the document's verdict ([`DocumentType::judge`]).
const STALE_TAXES: &str = "Податки в документі не відповідають нарахуванням або іншим документам. Перерахуйте документ («Заповнити» у формі або повторний розрахунок зарплати) і запишіть його.";

/// Whether the stored taxes and ESV of `doc` differ from what its rows give now (a card, a rate or
/// another document of the month changed after it was saved). This is the one rule of both the
/// posting validation and the verdict the form warns with ([`DocumentType::judge`]).
fn taxes_stale(env: &Env<'_>, doc: &Document, p: Period) -> Result<bool> {
    Ok(stored_taxes(env, doc, p)?.is_none())
}

/// The computed taxes that the stored ones of `doc` match; `None` if they are stale. A payroll of
/// an open month saved before an update keeps the taxes of the former rules
/// ([`crate::model::changed_rules`]): it is posted again as it is, and the closing names what the
/// changed rules give ([`crate::payroll::rules::former_rules`]).
pub(crate) fn stored_taxes(
    env: &Env<'_>,
    doc: &Document,
    p: Period,
) -> Result<Option<calc::taxes::TaxResult>> {
    let fresh = calc::taxes::compute_taxes(env, doc, p)?;
    if matches_stored(doc, &fresh) {
        return Ok(Some(fresh));
    }
    let former = env.with_rules(RulesOf::Former, || calc::taxes::compute_taxes(env, doc, p))?;
    Ok(matches_stored(doc, &former).then_some(former))
}

fn matches_stored(doc: &Document, taxes: &calc::taxes::TaxResult) -> bool {
    let mut expected = doc.clone();
    calc::taxes::write_taxes(&mut expected, taxes);
    strip(expected.tables.get(T_TAXES)) == strip(doc.tables.get(T_TAXES))
        && strip(expected.tables.get(T_ESV)) == strip(doc.tables.get(T_ESV))
}

fn strip(rows: Option<&Vec<Row>>) -> Vec<Row> {
    rows.map(|rows| {
        rows.iter()
            .map(|r| {
                let mut r = r.clone();
                r.retain(|k, _| !k.ends_with('$'));
                r
            })
            .collect()
    })
    // saturate: an optional value that was not entered means none (0 / empty), as the form shows it
    .unwrap_or_default()
}

/// Invariants of the monthly payroll (`module_sdk_ledger::typed::DocInvariants`): the month and the
/// date in it, the accruals or the separate accrual documents of the month, the employees of the
/// organization, the month of action (a recalculation: a past one), amounts not zero, days not
/// negative; then voluntary deductions within the pay (ст. 128 КЗпП), one posted payroll per month,
/// and stored taxes that match the current state. The document is read as a draft: a malformed
/// month is «no month», a malformed month of action is reported with its own text, a malformed
/// amount or days is not checked here (the generic checks report it), and a malformed tax value is
/// reported as the error of its field.
impl DocInvariants for PayrollAccrual {
    type Reading = DocDraft<PayrollAccrual>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let Some(p) = doc.header.period else {
            return Err(Error::field(
                PayrollAccrualHeader::F.period.name(),
                "Місяць нарахування має формат РРРР-ММ, наприклад 2026-03",
            ));
        };
        let (org, date) = (doc.doc.org, doc.doc.date);
        if !p.contains(date) {
            errors.push(FieldError::new(
                "date",
                format!(
                    "Дата документа має належати місяцю нарахування ({}); зазвичай це останній день місяця",
                    p.label_ua()
                ),
            ));
        }
        let env = Env::load(ctx, org)?;
        let rows = &doc.tables.accruals;
        if rows.is_empty()
            && crate::payroll::documents::interim::load_month(ctx, &org, p)?.is_empty()
        {
            errors.push(FieldError::new(
                T_ACCRUALS,
                "Немає нарахувань: виконайте розрахунок зарплати або додайте рядки",
            ));
        }
        check_accruals(doc, ctx, &env, p, errors)?;
        errors.extend(calc::final_month::twice(&env, &doc.doc, p)?);
        Error::check(std::mem::take(errors))?;

        check_voluntary_deductions(doc, ctx)?;
        check_only_payroll_of_month(doc, ctx, p)?;
        // The stored taxes must match the current state.
        if taxes_stale(&env, &doc.doc, p)? {
            return Err(Error::business(STALE_TAXES));
        }
        Ok(())
    }
}

/// The accrual rows: an employee of the organization, the month of action (a recalculation: a past
/// one), an amount not zero, days not negative.
fn check_accruals(
    doc: &DocDraft<PayrollAccrual>,
    ctx: &dyn module_sdk_ledger::PostingReads,
    env: &Env<'_>,
    p: Period,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let org = doc.doc.org;
    let f = AccrualLine::F;
    for (i, row) in doc.tables.accruals.iter().enumerate() {
        if let Some(emp) = row.employee
            && let Some(item) = ctx.catalog_item_opt(&emp.id())?
            && item.org != Some(org)
        {
            errors.push(ACCRUALS.row_error(
                i,
                f.employee,
                format!("працівник «{}» належить іншій організації", item.name),
            ));
        }
        let action = if doc.malformed_in_row(ACCRUALS, i, f.action_period) {
            errors.push(ACCRUALS.row_error(i, f.action_period, "період дії має формат РРРР-ММ"));
            None
        } else {
            // saturate: an open end (no «по» date) is treated as the date it is compared with
            Some(row.action_period.unwrap_or(p))
        };
        let kind = row.kind.and_then(|k| env.kinds.get(&k.id()));
        if let (Some(k), Some(a)) = (kind, action)
            && k.method == Method::Retro
            && a >= p
        {
            errors.push(ACCRUALS.row_error(
                i,
                f.action_period,
                format!(
                    "перерахунок стосується минулих періодів — період дії має бути ранішим за {}",
                    p.label_ua()
                ),
            ));
        }
        if !doc.malformed_in_row(ACCRUALS, i, f.amount) && row.amount.is_none_or(|a| a.is_zero()) {
            errors.push(ACCRUALS.row_error(i, f.amount, "сума нарахування не може бути нульовою"));
        }
        if row.days.is_some_and(|d| d < 0) {
            errors.push(ACCRUALS.row_error(i, f.days, "кількість днів не може бути від'ємною"));
        }
    }
    Ok(())
}

/// ст. 128 КЗпП: voluntary deductions may not make the pay negative.
fn check_voluntary_deductions(
    doc: &DocDraft<PayrollAccrual>,
    ctx: &dyn module_sdk_ledger::PostingReads,
) -> Result<()> {
    let tf = TaxLine::F;
    doc.strict_fields(
        &[],
        &[
            TAXES.column(tf.to_pay),
            TAXES.column(tf.deductions),
            TAXES.column(tf.employee),
        ],
    )?;
    for t in &doc.tables.taxes {
        if t.to_pay.is_some_and(|a| a.is_negative())
            && t.deductions.is_some_and(|a| a.is_positive())
        {
            let name = match t.employee {
                Some(e) => Employee::load(ctx, &e.id())?.name,
                None => String::new(),
            };
            return Err(Error::field(
                crate::payroll::calc::T_DEDUCTIONS,
                format!(
                    "{name}: утримання перевищують суму до виплати — зменште добровільні утримання"
                ),
            ));
        }
    }
    Ok(())
}

/// Whether another payroll of the month is posted: a second one cannot be posted
/// ([`check_only_payroll_of_month`]), so «Заповнити» says so before the document is filled.
fn no_other_payroll(ctx: &dyn module_sdk_ledger::InteractiveReads, doc: &Document) -> Result<()> {
    let Some(p) = doc_period(doc)? else {
        return Ok(());
    };
    let mut filter = DocFilter {
        org: Some(doc.org),
        types: Some(vec![ACCRUAL_DOC.into()]),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    };
    filter.where_.push(PayrollAccrualHeader::K.period.eq(&p));
    let posted = document_heads_whole(ctx, filter)?;
    match posted.iter().find(|d| d.id != doc.id) {
        Some(other) => Err(second_payroll(ctx, &other.id, p)?),
        None => Ok(()),
    }
}

/// The error of a second payroll of month `p` next to the posted `other`.
fn second_payroll(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    other: &Id,
    p: Period,
) -> Result<Error> {
    // saturate: a document without a title shows an empty one
    let title = ctx.document_title(other)?.unwrap_or_default();
    Ok(Error::business(format!(
        "За {} уже проведено «{title}». Внесіть зміни в той документ або скасуйте його проведення.",
        p.label_ua()
    )))
}

/// One posted payroll per organization and month.
fn check_only_payroll_of_month(
    doc: &DocDraft<PayrollAccrual>,
    ctx: &dyn module_sdk_ledger::PostingReads,
    p: Period,
) -> Result<()> {
    let others = calc::PayrollDocs::load(ctx, &doc.doc.org, Some(AnyDocRef(doc.doc.id)))?;
    if let Some(ids) = others.by_period.get(&p)
        && let Some(other) = ids.first()
    {
        return Err(second_payroll(ctx, other, p)?);
    }
    Ok(())
}

/// Registers the document type and its print forms.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.document(PayrollAccrualType)
        .typed::<PayrollAccrual>()
        .invariants()
        // Deducting an unspent advance (ст. 127 КЗпП, Дт 661 Кт 372) is a legal operation of the
        // mirror of 372.
        .legal_path("engine.accountable_matches_ledger");
    // The sheet prints the accrual, the advance and the report of the same name, so it is a form of
    // several targets, registered by the verb (the first form of the module; `print_forms` keeps
    // its order).
    m.print_form(print::payroll_sheet::PayrollSheet);
}

/// «Розрахунок застарів» of the stored accrual `doc`: a copy of it is filled by «Заповнити» and
/// recalculated as a save would do. If one of its totals (as the form labels them) would change,
/// the warning reads «Розрахунок застарів: Нараховано — було X, стане Y; …». A month that
/// «Заповнити» rejects (nobody worked, no month) gives no warning: the posting says why. The trial
/// runs inside the judgement of the document and is kept as its verdict, once per saved version and
/// state of the data it read.
fn stale_totals(ctx: &dyn PostingReads, doc: &Document) -> Result<Option<String>> {
    let mut fresh = doc.clone();
    match crate::payroll::calc::fill::fill_rows(ctx, &mut fresh, false)
        .and_then(|()| calc::recompute(ctx, &mut fresh))
    {
        Ok(()) => {}
        Err(e) if matches!(e.code(), 1001 | 1006) => return Ok(None),
        Err(e) => return Err(e),
    }
    let t = PayrollAccrualTotals::F;
    let totals = [
        (t.accrued, "Нараховано"),
        (t.pdfo, "ПДФО"),
        (t.military_levy, "Військовий збір"),
        (t.esv, "ЄСВ"),
        (t.to_pay, "До виплати"),
    ];
    let mut changes = Vec::new();
    for (field, label) in totals {
        // saturate: a total the form does not hold is a zero amount
        let was = doc.totals.read(field)?.unwrap_or_default();
        // saturate: a total the form does not hold is a zero amount
        let now = fresh.totals.read(field)?.unwrap_or_default();
        if was != now {
            changes.push(format!(
                "{label} — було {}, стане {}",
                module_sdk_ledger::kernel::format_amount_ua(was),
                module_sdk_ledger::kernel::format_amount_ua(now)
            ));
        }
    }
    Ok((!changes.is_empty()).then(|| {
        format!(
            "Розрахунок застарів: {}. Дані, з яких його пораховано, змінилися після запису: перерахуйте документ («Заповнити») і запишіть його",
            changes.join("; ")
        )
    }))
}
