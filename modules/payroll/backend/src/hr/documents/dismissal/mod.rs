//! Document `hr.dismissal` «Звільнення» (наказ за типовою формою № П-4). It closes the employment
//! in `payroll.hr` and itself accrues the compensation for unused vacation (КЗпП ч. 1 ст. 83, Закон
//! «Про відпустки» ч. 1 ст. 24: for all unused days; the average follows Порядок № 100, п. 2
//! абз. 1–2, п. 7), so that it is paid on the day of dismissal (ч. 1 ст. 116 КЗпП: the deadline
//! only; see [`crate::payroll::interim`]). Its additional rules are in [`validate`], and dismissal
//! as a disciplinary action is in [`disciplinary`].

pub mod disciplinary;
pub mod rights;
pub mod print {
    pub mod dismissal_amounts_notice;
    pub mod dismissal_order;
}
mod calc;
pub mod model;
pub mod norms;
pub mod validate;

pub(crate) use calc::compute;
pub use model::{DismissalBasis, DismissalHeader};

use crate::hr::documents::disciplinary_action::DisciplinaryAction;
use crate::hr::rules::notices::HrDocNotice as N;
use chrono::{Days, NaiveDate};
use module_sdk_ledger::document::BasedOnCheck;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel::Days as DayCount;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kernel::FractionalDays;
use module_sdk_ledger::kernel::words;
use module_sdk_ledger::kinds::Employee as EmployeeKind;
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::words::{Gender, number_in_words, plural};
use module_sdk_ledger::typed::{AnyDocRef, DocDraft, DocInvariants, FieldSet, Ref, TypedRow};

use crate::domain::text::fmt_date;
use crate::hr::documents::common::{average_gap_warning, header_employee, load_employee_opt};
use crate::hr::model::policy::{HrPolicy, VacationDaysRounding};
use crate::hr::queries::employment::{Absence, Absences, Timeline, doc_types};
use crate::hr::queries::vacation_rights::round_days;
use crate::hr::registers::payroll_hr::{HrTermsRecord, TermsEvent};
use crate::hr::registers::{DocId, info_write};
use crate::payroll::{Rates, interim};

module_sdk_ledger::document_kind!(
    /// «Звільнення».
    pub Dismissal = doc_types::DISMISSAL
);

impl DocumentType for Dismissal {
    /// Judges a posted document whose average the accruals of its base period no longer give
    /// (`average_check`): once per saved version, kept as the verdict of the document.
    fn judges(&self) -> bool {
        true
    }

    fn judge(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
    ) -> Result<module_sdk_ledger::DocJudgement> {
        crate::hr::documents::average_check::judge(ctx, doc)
    }

    fn meta(&self) -> DocumentTypeMeta {
        interim::with_last_payment_tables(
            DocumentTypeMeta::of(doc_types::DISMISSAL, "Звільнення", "Звільнення")
.total_labels(&[total_labels::TOTAL, ("accrued", "Нараховано"), ("pdfo", "ПДФО"), ("militaryLevy", "Військовий збір"), ("toPay", "До виплати")]).moves(&["payroll.accruals", "payroll.taxes", "payroll.deductions", "payroll.settlements", "hr.vacation_days"])
                .number_prefix("ЗВЛ-")
                .printable()
                // A dismissal as a disciplinary action (ст. 147 КЗпП).
                .based_on_optional(&[crate::hr::documents::disciplinary_action::DISCIPLINARY_ACTION])
                // A dismissal as a disciplinary action follows the order of that action (ст. 147,
                // 149 КЗпП) and cannot be dated before it.
                .base_date(
                    BaseDate::consumes("звільняють за вже застосованим стягненням (ст. 147, 149 КЗпП)")
                        .field(DismissalHeader::F.disciplinary_action.name())
                        .message("Наказ «{base}» пізніший за наказ про звільнення від {date}: {reason}. Оберіть стягнення не пізніше {date} або змініть дату наказу про звільнення"),
                )
                // The action fills the employee and its own field «Дисциплінарне стягнення», which
                // validation checks against the employee.
                .base_side_none("the disciplinary action only fills the employee and the field «Дисциплінарне стягнення», which the validation checks against the employee of the dismissal")
                // Groups are set on the header fields; the employee, the last working day and the
                // article are the dismissal itself.
                .fields(DismissalHeader::field_metas()),
        )
    }

    fn based_on_check(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        src: &Document,
    ) -> Result<BasedOnCheck> {
        crate::hr::documents::dismissal::disciplinary::dismissal_based_on_check(src)
    }

    /// A new order pays everything due on the day of the dismissal (ст. 116 КЗпП), the days of its
    /// month too.
    fn new_draft(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        _based_on: Option<&Document>,
    ) -> Result<()> {
        doc.header.write(DismissalHeader::F.accrue_salary, true);
        Ok(())
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        compute(ctx, doc)
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let h = DismissalHeader::read(&doc.header)?;
        let mut set = MovementSet::new();
        set.info(info_write(
            &dismissal_record(doc, h.employee),
            doc.org,
            h.dismissal_date + Days::new(1),
        ));
        interim::post(ctx, doc, &mut set)?;
        crate::hr::documents::dismissal::rights::post_dismissal(ctx, doc, &mut set)?;
        Ok(set)
    }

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

        // Warns if the stored withholdings are behind the rows; posting rejects the document with
        // the same text.
        out.notices(interim::stale_warning(ctx, doc)?);
        out.notices(crate::hr::documents::dismissal::disciplinary::dismissal_warnings(doc)?);
        out.notices(severance_warnings(ctx, doc)?);
        out.notices(month_pay_notice(ctx, doc)?);
        out.notices(month_pay_warnings(ctx, doc)?);

        // ст. 83 КЗпП, ст. 24 Закону «Про відпустки»: on dismissal the compensation is paid for
        // all unused days
        let f = DismissalHeader::F;
        let days = unused_days(doc)?;
        let proposed = proposed_days(ctx, doc)?;

        // A fractional balance: how the policy rounded it.
        if let (Some(exact), Some(whole)) = (proposed_exact(doc)?, proposed)
            && FractionalDays::from(DayCount::new(whole)) != exact
        {
            let up = days_rounding(ctx, doc)? == VacationDaysRounding::Up;
            out.notice(Notice::on(
                N::DismissalDaysRounded,
                FieldError::new(
                    f.unused_vacation_days.name(),
                    format!(
                        "Залишок {} → до компенсації {whole} (облікова політика, п. 10.10: {})",
                        exact.format_ua(),
                        if up {
                            "округлення вгору — значення «Угору»; арифметичне — «Арифметично»"
                        } else {
                            "арифметичне округлення; округлення вгору — значення «Угору»"
                        }
                    ),
                ),
            ));
        }
        if let Some(proposed) = proposed
            && days < proposed
        {
            out.notice(Notice::on(N::DismissalFewerCompensationDays, FieldError::new(
                f.unused_vacation_days.name(),
                format!(
                    "Компенсується {days} з {} відпустки за залишком: при звільненні компенсацію виплачують за всі невикористані дні (ст. 83 КЗпП, ст. 24 Закону «Про відпустки»). Перевірте залишок або кількість днів",
                    words::counted(
                        proposed.unsigned_abs(),
                        ["невикористаного дня", "невикористаних днів", "невикористаних днів"]
                    )
                ),
            )));
        }

        // ст. 116 КЗпП: all sums owed are paid on the day of dismissal. So what was accrued earlier
        // and is still unpaid is named, so that a payment «за місяць» does not leave it behind.
        if let (Some(date), Some(emp)) = (
            doc.header.read(f.dismissal_date)?,
            doc.header.read(f.employee)?,
        ) {
            let bound = if doc.seq > 0 {
                MomentBound::Before(doc.moment())
            } else {
                MomentBound::end_of_day(doc.date)
            };
            let owed = crate::payroll::payslip_owed(ctx, &doc.org, emp, bound)?;
            if owed.is_positive() {
                out.notice(Notice::on(N::DismissalOwedUnpaid, FieldError::new(
                    f.dismissal_date.name(),
                    format!(
                        "Працівникові не виплачено {} грн, нарахованих раніше (рахунки 661, 663). При звільненні всі належні суми виплачуються в день звільнення, {} (ст. 116 КЗпП): включіть їх у виплату разом з остаточним розрахунком",
                        crate::domain::text::fmt_amount(owed),
                        module_sdk_ledger::kernel::format_date_ua(date)
                    ),
                )));
            }
        }

        Ok(())
    }

    /// Warnings that read the books and other orders (warnings of the posting, not of the form):
    /// the average of a posted order gone stale, the earlier disciplinary action, the guarantees of
    /// ст. 184 КЗпП (the absences), the vacation rights and the gaps of the average earnings.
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

        // While the stamp of the fill holds, its warnings are used: the averages are not computed
        // again and are not stale.
        let stamped = crate::hr::documents::common::stamped(ctx, doc)?;

        // Catches a document posted with a preliminary average whose base month is accrued now.
        if stamped.is_none()
            && let Some(stale) = crate::hr::documents::average_check::warning(ctx, doc)?
        {
            out.notices(crate::payroll::PayrollNotice::kept(vec![stale])?);
        }
        out.notices(
            crate::hr::documents::dismissal::disciplinary::earlier_action_warnings(ctx, doc)?,
        );
        out.notices(crate::hr::documents::dismissal::validate::dismissal_warnings(ctx, doc)?);
        out.notices(crate::hr::documents::dismissal::rights::dismissal_rights_warnings(ctx, doc)?);
        let f = DismissalHeader::F;

        // The payroll of the month is posted: the storno of the days granted in advance waits for
        // that payroll calculated again.
        if let (Some(date), Some(advance)) = (
            doc.header.read(f.dismissal_date)?,
            doc.header
                .read(f.advance_vacation_days)?
                .filter(|d| d.is_positive()),
        ) && DismissalHeader::reverses_advance_vacation(&doc.header)?
        {
            out.notices(crate::payroll::late_dismissal_notice(
                ctx,
                doc,
                date,
                &advance.format_ua(),
                f.advance_vacation_days.name(),
            )?);
        }
        let days = unused_days(doc)?;

        // The base periods of the compensation and the severance reach months before the start of
        // accounting that have no earnings (Порядок № 100, п. 2).
        if let Some(date) = doc.header.read(f.dismissal_date)? {
            if days > 0 {
                let gaps = match &stamped {
                    Some(w) => w.base.clone(),
                    None => average_gap_warning(ctx, doc, f.avg_daily.name(), |i| {
                        i.order_100(ctx, date)
                            .map(|r| r.gap_warnings(f.avg_daily.name()))
                    })?,
                };
                out.notices(crate::payroll::PayrollNotice::kept(gaps)?);
                if let Some(emp) = load_employee_opt(ctx, doc)? {
                    let r = calc::rights_at_dismissal(ctx, doc, &emp, date)?;
                    out.notices(
                        crate::hr::documents::vacation_compensation::calc::before_2024_gap_warning(
                            ctx,
                            doc,
                            r.as_ref(),
                            date,
                            days,
                            days_rounding(ctx, doc)?,
                            f.compensation.name(),
                        )?,
                    );
                }
            }
            if doc
                .header
                .read(f.severance_months)?
                .is_some_and(|m| m > Exact::ZERO)
            {
                let gaps = match &stamped {
                    Some(w) => w.sums.clone(),
                    None => average_gap_warning(ctx, doc, f.avg_monthly.name(), |i| {
                        i.order_100_other(ctx, date)
                            .map(|x| x.0.gap_warnings(f.avg_monthly.name()))
                    })?,
                };
                out.notices(crate::payroll::PayrollNotice::kept(gaps)?);
            }
        }

        Ok(())
    }
}

/// Whether the order accrues the pay of its month itself (`accrueSalary`): then the payroll of the
/// month leaves those days out.
pub(crate) fn accrues_month_pay(doc: &Document) -> Result<bool> {
    doc.header.read_or_default(DismissalHeader::F.accrue_salary)
}

/// Why the order that is to accrue the pay of its month does not: the payroll of the month has the
/// days, or must reverse the vacation pay of the days granted in advance.
fn month_pay_notice(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Notice>> {
    let f = DismissalHeader::F;
    let (Some(date), Some(emp)) = (
        doc.header.read(f.dismissal_date)?,
        doc.header.read(f.employee)?,
    ) else {
        return Ok(None);
    };
    if !doc.header.read_or_default(f.accrue_salary)? || doc.header.read(f.month_pay)?.is_some() {
        return Ok(None);
    }
    let month = Period::of(date).label_ua();
    let text = if !Rates::computed_on(ctx, date)? {
        format!(
            "Зарплату за {month} програма не нараховує: у ній немає ставок і меж тих років. Розрахунки з оплати праці на початок обліку введіть вступними залишками"
        )
    } else if DismissalHeader::reverses_advance_vacation(&doc.header)? {
        format!(
            "Зарплату за {month} нарахує зарплата за місяць: вона ж сторнує відпускні за дні, надані авансом, і утримує борг у межах 20 % (ч. 1 ст. 128 КЗпП). Розрахуйте її в день звільнення, щоб виплатити всі суми вчасно (ст. 116 КЗпП)"
        )
    } else if let Some(title) = crate::payroll::salary_accrued_by(ctx, doc, emp.id(), date)? {
        format!(
            "Зарплату за {month} працівникові вже нараховано документом «{title}», тож звільнення її не повторює. Розрахуйте зарплату за {month} ще раз: вона залишить дні до звільнення"
        )
    } else {
        return Ok(None);
    };
    Ok(Some(Notice::on(
        N::DismissalMonthPayElsewhere,
        FieldError::new(f.accrue_salary.name(), text),
    )))
}

/// The warnings about the pay of the month that the order accrued.
fn month_pay_warnings(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<Notice>> {
    let f = DismissalHeader::F;
    let Some(date) = doc.header.read(f.dismissal_date)? else {
        return Ok(Vec::new());
    };
    if doc.header.read(f.month_pay)?.is_none() {
        return Ok(Vec::new());
    }
    crate::payroll::final_month_notices(ctx, doc, date, f.month_pay.name())
}

/// Warnings about the severance in minimum wages (п. 3 ст. 36 КЗпП). Under ч. 3 ст. 119, a
/// called-up employee keeps the job during the special period, so this basis is only for those the
/// guarantee does not cover (the norm `hr.military_service_keeps_job`). Also the sum the document
/// computed, so that the accountant sees it is not a number of average earnings.
fn severance_warnings(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<Notice>> {
    let f = DismissalHeader::F;
    let mut out = Vec::new();
    let (Some(basis), Some(date)) = (
        doc.header.read(f.basis_code)?,
        doc.header.read(f.dismissal_date)?,
    ) else {
        return Ok(out);
    };
    if basis == DismissalBasis::Art36P3 && norms::MILITARY_SERVICE_KEEPS_JOB.in_force(ctx, date)? {
        out.push(Notice::on(N::DismissalConscriptGuarantee, FieldError::new(
            f.basis_code.name(),
            format!(
                "Під час особливого періоду за працівником, призваним на військову службу, зберігаються місце роботи і посада (ч. 3 ст. 119 КЗпП) — звільнення за «{}» можливе, лише якщо ця гарантія на нього не поширюється",
                basis.article()
            ),
        )));
    }
    if let Some(norms::SeveranceRow {
        kind: norms::SeveranceKind::MinWages,
        value,
        ..
    }) = norms::severance_of(ctx, basis, date)?
        && let Some(sum) = doc.header.read(f.severance)?
    {
        out.push(Notice::on(
            N::DismissalSeverancePay,
            FieldError::new(
                f.severance.name(),
                format!(
                    "Вихідна допомога — {}: {} (ст. 44 КЗпП)",
                    min_wages_words(value),
                    module_sdk_ledger::format::amount(sum)
                ),
            ),
        ));
    }
    Ok(out)
}

/// «дві мінімальні заробітні плати» for `n`.
fn min_wages_words(n: u32) -> String {
    format!(
        "{} {}",
        number_in_words(u64::from(n), Gender::Feminine),
        plural(
            u64::from(n),
            [
                "мінімальна заробітна плата",
                "мінімальні заробітні плати",
                "мінімальних заробітних плат"
            ]
        )
    )
}

/// The exact unused days of the balance (`unusedVacationDaysProposed`), when there are any.
fn proposed_exact(doc: &Document) -> Result<Option<FractionalDays>> {
    Ok(doc
        .header
        .read(DismissalHeader::F.unused_vacation_days_proposed)?
        .map(FractionalDays::positive_part))
}

/// The unused days that the balance suggests: whole days, rounded by the policy
/// `hr.vacationDaysRounding` on the dismissal date (`ARITHMETIC`, the default, rounds half up; `UP`
/// rounds up). The accepted method: no automatic rounding up by default.
fn proposed_days(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Option<i64>> {
    let Some(exact) = proposed_exact(doc)? else {
        return Ok(None);
    };
    let rounding = days_rounding(ctx, doc)?;
    Ok(round_days(exact, rounding)
        .whole_days()
        .map(module_sdk_ledger::kernel::Days::get))
}

/// The policy `hr.vacationDaysRounding` on the dismissal date (the date of the order without it).
pub(crate) fn days_rounding(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<VacationDaysRounding> {
    // While the last working day is blank, the policy of the order date applies (a damaged date is
    // an error of the field).
    let on = match doc.header.read(DismissalHeader::F.dismissal_date)? {
        Some(d) => d,
        None => doc.date,
    };
    Ok(HrPolicy::for_org(ctx, &doc.org, on)?.vacation_days_rounding)
}

/// The compensated unused days on the form (blank means none; a damaged value is an error of the
/// field).
fn unused_days(doc: &Document) -> Result<i64> {
    Ok(doc
        .header
        .read(DismissalHeader::F.unused_vacation_days)?
        // saturate: a dismissal without days of unused vacation compensates none
        .map_or(0, DayCount::get))
}

/// The record of `payroll.hr` that closes the employment the day after the last working day: the
/// event and the number of the order only (the stored value `{"event", "number"}`).
fn dismissal_record(doc: &Document, employee: Ref<EmployeeKind>) -> HrTermsRecord {
    HrTermsRecord {
        employee,
        order: DocId(doc.id),
        event: Some(TermsEvent::Dismissal),
        kind: None,
        division: None,
        position: None,
        salary: None,
        work_rate: None,
        work_schedule: None,
        contract_kind: None,
        contract_end: None,
        probation_end: None,
        replaces_employee: None,
        end_date: None,
        indexation_raise: false,
        return_of_temp: false,
        number: Some(doc.number.clone()),
    }
}

/// The invariants of the dismissal order (`module_sdk_ledger::typed::DocInvariants`): the days and
/// the severance, the month of the compensation, the employment on the last working day, the
/// guarantees ([`validate`]), the disciplinary action ([`disciplinary`]) and the absences after the
/// dismissal. The order is read as a draft; a malformed value is an error of its field and stops
/// the document's own checks.
impl DocInvariants for Dismissal {
    type Reading = DocDraft<Dismissal>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let (f, h) = (DismissalHeader::F, &doc.header);
        if h.unused_vacation_days.is_some_and(|days| days.get() < 0) {
            errors.push(
                f.unused_vacation_days
                    .error("Кількість днів відпустки не може бути від'ємною"),
            );
        }
        if h.severance_months
            .is_some_and(|months| months < Exact::ZERO)
        {
            errors.push(
                f.severance_months
                    .error("Кількість середніх місячних заробітків не може бути від'ємною"),
            );
        }

        // A blank number is none: the order pays no compensation or no severance.
        let compensated = h
            .unused_vacation_days
            .is_some_and(|days| days.is_positive());

        // saturate: a blank number of monthly averages is no severance
        let months = h.severance_months.unwrap_or_default();

        // The basis exists on the dismissal date (the norm `hr.dismissal_bases`) and its severance
        // (ст. 44 КЗпП, the norm `hr.severance_minimums`).
        if let (Some(basis), Some(date)) = (h.basis_code, h.dismissal_date) {
            errors.extend(basis_error(ctx, basis, date)?);
            errors.extend(severance_error(ctx, basis, date, months)?);
        }
        let month_pay = h.month_pay.is_some();
        if month_pay
            && let (Some(emp), Some(date)) = (h.employee, h.dismissal_date)
            && let Some(text) = crate::payroll::final_month_error(ctx, &doc.doc, emp.id(), date)?
        {
            errors.push(f.month_pay.error(text));
        }
        if let Some(date) = h.dismissal_date
            && (month_pay || compensated || months > Exact::ZERO || h.severance_min_wages.is_some())
            && Period::of(date) != Period::of(doc.doc.date)
        {
            errors.push(FieldError::new(
                "date",
                format!(
                    "Зарплата за дні місяця, компенсація відпустки й вихідна допомога нараховуються в місяці звільнення: дата документа має належати місяцю {}",
                    Period::of(date).label_ua()
                ),
            ));
        }
        if let (Some(emp), Some(date)) = (
            header_employee(ctx, &doc.doc.org, h.employee, errors)?,
            h.dismissal_date,
        ) {
            let tl =
                Timeline::load_excluding(ctx, &doc.doc.org, &emp, Some(AnyDocRef(doc.doc.id)))?;
            if !tl.is_employed_on(date) {
                errors.push(f.dismissal_date.error(format!(
                    "Працівник «{}» не працює в організації {}",
                    emp.name,
                    fmt_date(date)
                )));
            }
            validate::validate_dismissal(ctx, doc, &emp, date, errors)?;
            disciplinary::validate_dismissal(ctx, doc, &emp, date, errors)?;
            let absences = Absences::load(ctx, &doc.doc.org, None)?;
            // An open mobilization ends with the employment (ст. 119 ч. 3 КЗпП: «до дня фактичного
            // звільнення»). A sick leave whose benefit does not depend on the dismissal goes on
            // after it (ч. 2 ст. 15 Закону № 1105-XIV), if it began in the employment.
            let goes_on = |a: &Absence| {
                a.is_sick() && a.from <= date && crate::payroll::paid_after_dismissal(&a.cause)
            };
            for a in absences
                .of(&emp.id)
                .filter(|a| a.to > date && !a.open_end && !goes_on(a))
            {
                errors.push(f.dismissal_date.error(format!(
                    "Після дати звільнення триває {} {} ({}): скоротіть її або змініть дату звільнення",
                    a.kind.label(),
                    a.number,
                    a.period_text()
                )));
            }
        }

        Ok(())
    }
}

/// The error of a basis that the law does not have on the date (the norm `hr.dismissal_bases`).
fn basis_error(
    ctx: &dyn module_sdk_ledger::PostingReads,
    basis: DismissalBasis,
    date: NaiveDate,
) -> Result<Option<FieldError>> {
    let Some(later) = norms::basis_not_in_force(ctx, basis, date)? else {
        return Ok(None);
    };
    let text = match later {
        Some(v) => format!(
            "Підстава «{}» діє з {}{}",
            basis.article(),
            fmt_date(v.valid_from),
            if v.act.is_empty() {
                String::new()
            } else {
                format!(" ({})", v.act)
            }
        ),
        None => format!(
            "Підстави «{}» на {} у законі немає",
            basis.article(),
            fmt_date(date)
        ),
    };
    Ok(Some(DismissalHeader::F.basis_code.error(text)))
}

/// The error of the number of average monthly wages against the severance of the basis (ст. 44
/// КЗпП, the norm `hr.severance_minimums`): fewer than the minimum, or a number where the order
/// counts the severance itself, from the minimum wages.
fn severance_error(
    ctx: &dyn module_sdk_ledger::PostingReads,
    basis: DismissalBasis,
    date: NaiveDate,
    months: Exact,
) -> Result<Option<FieldError>> {
    let Some(row) = norms::severance_of(ctx, basis, date)? else {
        return Ok(None);
    };
    let text = match row.kind {
        norms::SeveranceKind::AvgMonthsMin if months < Exact::new(Decimal::from(row.value)) => {
            format!(
                "За цією підставою вихідна допомога — не менше {} (ст. 44 КЗпП)",
                norms::at_least_words(row.value)
            )
        }
        norms::SeveranceKind::MinWages if !months.is_zero() => format!(
            "За цією підставою вихідна допомога — {} (ст. 44 КЗпП), документ рахує її сам: кількість середніх місячних заробітків не заповнюється",
            min_wages_words(row.value)
        ),
        norms::SeveranceKind::AvgMonthsMin | norms::SeveranceKind::MinWages => return Ok(None),
    };
    Ok(Some(DismissalHeader::F.severance_months.error(text)))
}

/// Registers the document type and its print forms.
pub fn register(m: &mut ModuleBuilder<'_>) {
    // The norms of the dismissal bases and of the severance. Their built-in versions are in
    // `norms/hr.yaml`, which the HR model registers (`hr::model::register`).
    m.norms(norms::DEFS);
    m.document(Dismissal)
        .print(print::dismissal_order::DismissalOrder)
        .print(print::dismissal_amounts_notice::DismissalAmountsNotice)
        .typed::<Dismissal>()
        .invariants()
        .based_on::<DisciplinaryAction>();
}
