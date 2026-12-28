//! Document `payroll.salary_advance` («Нарахування за першу половину місяця»): the full calculation
//! of the salary for the working days of the 1st–15th, accrued and taxed with PDFO and military
//! levy on payment (ст. 115 КЗпП: wages at least twice a month; ПКУ пп. 168.1.2). It is filled by
//! `payroll.calculate {firstHalf: true}`; manual rows (e.g. a bonus paid with the first half) may
//! be added. For postings and registers, see [`crate::payroll::documents::interim`].
//!
//! The salary for the worked time is the minimum of ст. 115 КЗпП. When the policy sets a percentage
//! of the salary or a sum of the card, what is above that minimum is one more row
//! ([`method::Method`]).
//!
//! The monthly payroll accrues the salary of the whole month and cancels the first-half salary with
//! a negative row («Зараховано нарахування за першу половину місяця»). The PSP and the month's PDFO
//! and military levy are corrected there.
//!
//! The salary of the first half is a separate payment of wages (ст. 115 КЗпП), so the deductions
//! under the writs are withheld from it within its own limits (ст. 69 ч. 1, ст. 70 ч. 3 Закону
//! № 1404-VIII), as from the other separate payments. The monthly payroll withholds the rest of the
//! month's amount within the limits of what it pays itself.

pub(crate) mod above_month;
mod method;
mod not_accrued;
pub(crate) mod piece_rows;

use chrono::{Datelike, NaiveDate};
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::explain::Subject;
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::prelude::*;

use crate::hr::Employee;
use crate::hr::Timeline;
use crate::payroll::calc::salary::{RowTraces, salary_in_range, typed_amount};
use crate::payroll::calc::{
    AccrualRow, Env, PayrollDocs, T_ACCRUALS, accrual_rows, doc_period, final_month,
};
use crate::payroll::documents::interim::{self, ADVANCE_DOC};
use crate::payroll::documents::interim::{InterimTaxLine, InterimTotals};
use crate::payroll::documents::payroll_accrual::model::{ACCRUAL_EMPLOYEES, AccrualLine, WorkRate};
use crate::payroll::model::catalogs::accrual_kind::{AccrualKindItem, Method, kind_codes};
use module_sdk_ledger::kernel::{FractionalDays, Hours, Percent};
use module_sdk_ledger::kinds;
use module_sdk_ledger::links::Source;
use module_sdk_ledger::typed::{
    AnyDoc, DocDraft, DocFields, DocInvariants, DocTables, Link, Ref, TableId, TypedRow,
};

use self::piece_rows::PieceRows;

module_sdk_ledger::document_kind!(
    /// «Нарахування за першу половину місяця».
    pub SalaryAdvance = crate::payroll::documents::interim::ADVANCE_DOC
);

/// Last day of the first half of a month.
// not-a-norm: technical: the first half of a month ends on the 15th; ст. 115 КЗпП names no day («за першу половину місяця»)
pub const FIRST_HALF_LAST_DAY: u32 = 15;

pub fn first_half_end(p: Period) -> NaiveDate {
    p.first_day()
        .with_day0(FIRST_HALF_LAST_DAY - 1)
        .unwrap_or_else(|| p.last_day())
}

/// Salary rows of the first half of a month for every employee (working days of 1st–15th
/// without absences, the month's norm of working days).
pub fn generate(env: &Env<'_>, p: Period) -> Result<Vec<AccrualRow>> {
    Ok(generate_t(env, p, false)?
        .into_iter()
        .map(|(row, _)| row)
        .collect())
}

/// [`generate`] with, when `on`, the traces of the values each row was filled with (the worked
/// days, the norm and the salary: the same traces as in the monthly fill), for the explanation of
/// the filled values ([`crate::payroll::explain::salary::explain_advance_filled`]).
pub fn generate_t(env: &Env<'_>, p: Period, on: bool) -> Result<Vec<(AccrualRow, RowTraces)>> {
    let salary_kind = env.kinds.by_code(kind_codes::SALARY)?.id;
    // A dismissal that paid its month has these days.
    let docs = PayrollDocs::load_from(env.ctx, &env.org, p, None)?;
    let accrued = final_month::dismissal_rows(env, &docs, p)?;

    let piece = PieceRows::read_t(env, &docs, p, on)?.rows;

    let method = method::Method::read(env, p)?;
    let mut out = Vec::new();
    for emp in Employee::list(env.ctx, &env.org)? {
        let tl = Timeline::load(env.ctx, &env.org, &emp)?;
        let mut calc = salary_in_range(
            env,
            salary_kind,
            &emp,
            &tl,
            p,
            (p.first_day(), first_half_end(p)),
            None,
            on,
        )?;
        let above = match &method {
            Some(m) => m.apply((&emp, &tl), &mut calc, on)?,
            None => None,
        };

        // What is above the pay for the worked days goes with them: a dismissal paid these days.
        let settled = calc
            .rows
            .iter()
            .any(|row| accrued.iter().any(|a| final_month::covers(a, row)));
        let mut traces = calc.traces.into_iter();
        for mut row in calc.rows {
            // saturate: a missing key or an empty list adds nothing, so the total is zero
            let traces = traces.next().unwrap_or_default();
            if accrued.iter().any(|a| final_month::covers(a, &row)) {
                continue;
            }
            row.note.push_str(" — перша половина місяця");
            out.push((row, traces));
        }
        out.extend(above.filter(|_| !settled));
        out.extend(piece.iter().filter(|(r, _)| r.employee == emp.id).cloned());
    }
    Ok(out)
}

module_sdk_ledger::typed_document!(
    SalaryAdvance => header = SalaryAdvanceHeader, tables = SalaryAdvanceTables, totals = InterimTotals
);

/// The header: the month.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SalaryAdvanceHeader {
    #[field(
        key,
        label = "Місяць",
        hint = "Береться з дати документа, доки його не змінено вручну; заповнюється розрахунком за першу половину місяця",
        derived(crate::documents::follow::MONTH_OF_DATE_RULE, &["date"])
    )]
    pub period: Period,
}

/// A row of «Нарахування» for the first half of a month (salary for the worked days, or a bonus
/// entered by hand).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct AdvanceAccrualLine {
    #[field(party(role = EMPLOYEE),
        label = "Працівник",
        choice(crate::hr::worked_in_month())
    )]
    pub employee: Ref<kinds::Employee>,
    #[field(label = "Вид нарахування")]
    pub kind: Ref<AccrualKindItem>,
    #[field(label = "З")]
    pub date_from: Option<NaiveDate>,
    #[field(label = "По")]
    pub date_to: Option<NaiveDate>,
    /// The worked (working) days of the first half.
    #[field(label = "Дні", default)]
    pub days: i64,
    #[field(label = "Норма днів")]
    pub norm_days: Option<i64>,
    #[field(label = "Ставка")]
    pub work_rate: Option<WorkRate>,
    #[field(label = "Оклад")]
    pub base: Option<Amount>,
    #[field(label = "Сума")]
    pub amount: Amount,
    #[field(label = "Розрахунок", ctor = text)]
    pub note: Option<String>,
    // Keys that the calculation writes besides the columns of the form (`AccrualRow::to_row`: a row
    // of the payroll) and the payroll reads back (`AccrualRow::from_row`). They are not shown but
    // kept with the row, and declared so that the strict input knows them.
    #[field(no_meta)]
    pub action_period: Option<Period>,
    #[field(no_meta)]
    pub percent: Option<Percent>,
    #[field(no_meta)]
    pub source_doc: Option<Link<Source, AnyDoc>>,
    #[field(no_meta)]
    pub hours: Option<Hours>,
    #[field(no_meta)]
    pub bonus_from: Option<NaiveDate>,
    #[field(no_meta)]
    pub bonus_to: Option<NaiveDate>,
    #[field(no_meta)]
    pub exempt: Option<Amount>,
    #[field(no_meta)]
    pub short_days: Option<FractionalDays>,
    #[field(no_meta)]
    pub amount_manual: Option<bool>,
    #[field(no_meta)]
    pub esv_period: Option<Period>,
    #[field(no_meta)]
    pub alimony_base: Option<bool>,
}

/// The table parts: the accruals and the withholdings on payment.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct SalaryAdvanceTables {
    #[table(label = "Нарахування")]
    pub accruals: Vec<AdvanceAccrualLine>,
    #[table(label = "Утримання при виплаті")]
    pub taxes: Vec<InterimTaxLine>,
}

/// The accruals of the first half.
pub const ACCRUALS: TableId<AdvanceAccrualLine, SalaryAdvanceTables> =
    SalaryAdvanceTables::F.accruals;

pub struct SalaryAdvanceType;

impl DocumentType for SalaryAdvanceType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            ADVANCE_DOC,
            "Нарахування за першу половину місяця",
            "Нарахування за першу половину місяця",
        )
.total_labels(&[total_labels::TOTAL, ("accrued", "Нараховано"), ("pdfo", "ПДФО"), ("militaryLevy", "Військовий збір"), ("toPay", "До виплати")])
        .moves(&["payroll.accruals", "payroll.taxes", "payroll.deductions", "payroll.settlements"])
        .number_prefix("НПМ-")
        // There is a row per person of the staff, and the posting computes the taxes of each. With
        // a staff of ≈ 200 people this is over the budget of a click and within that of a heavy
        // document.
        .heavy_posting()
        .printable()
        .command(
            DocumentCommand::new(super::payroll_accrual::FILL, "Заповнити")
                .hint("Нарахування за першу половину місяця, як обробка «Розрахувати зарплату»; рядки, введені вручну, лишаються. У проведеному документі це перерахунок: документ перепроводиться, коли ви його запишете")
                .needs(&["period"]),
        )
        .header_of::<SalaryAdvanceHeader>()
        .table(TableMeta::of(ACCRUALS, ACCRUALS.label()))
        .table(interim::taxes_table(ACCRUAL_EMPLOYEES))
        // The deductions under the writs withheld from the salary of the first half.
        .table(interim::deductions_table())
    }

    fn new_draft(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        _based_on: Option<&Document>,
    ) -> Result<()> {
        // The end of the first half of the month asked for (`doc.new {date}`), else of today's. The
        // rule of «Місяць» gives the month, and it follows the date.
        doc.date = first_half_end(Period::of(doc.date));
        Ok(())
    }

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
        crate::payroll::calc::fill::fill_check(ctx, doc, true)
    }

    fn fill_press_refusals(&self) -> &'static [&'static str] {
        crate::payroll::calc::fill::PRESS_REFUSALS
    }

    fn explain_filled(&self, ctx: &ReadCtx<'_>, doc: &Document) -> Result<()> {
        crate::payroll::explain::salary::explain_advance_filled(ctx, doc)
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

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let Some(p) = doc_period(doc)? else {
            interim::write(doc, &[], &[]);
            return Ok(());
        };
        let env = Env::load(ctx, doc.org)?;
        let ex = ctx.explain();
        let f = AdvanceAccrualLine::F;
        let mut bases = crate::payroll::calc::salary::RowBasis::new(&env, p);
        for (i, row) in doc.rows_mut(T_ACCRUALS).iter_mut().enumerate() {
            // The month of action of every row is the month of the document (kept in the row, not a
            // field of the form).
            row.write(AccrualLine::F.action_period, p);
            let salary = env
                .kinds
                .of_row(row)?
                .is_some_and(|k| k.method == Method::Salary);
            if !salary {
                continue;
            }
            // Pay for the time worked in the first half follows the pay system of the terms, by the
            // same rule as for the month (an hourly row is not rewritten as «тариф × дні / норма»).
            let basis = bases.of(row)?;
            let mut c = ex.calc();
            if let Some(v) = crate::payroll::calc::salary::salary_row_t(&mut c, row, i, basis)
                && typed_amount::settle(row, v.amount())?
            {
                ex.put(
                    || Subject::cell(T_ACCRUALS, i, f.amount.name()),
                    c.finish(crate::payroll::explain::salary::SALARY_BY_DAYS, &v),
                );
            }
        }
        let rows = accrual_rows(doc, p)?;
        let raw = doc.rows(T_ACCRUALS).to_vec();
        interim::retax(ctx, doc, &rows)?;
        // Keep the rows as entered (incomplete rows are reported by validation).
        doc.tables.insert(T_ACCRUALS.to_string(), raw);
        Ok(())
    }

    /// [`Phase::Edit`]: warns that the stored withholdings are behind the rows, exactly as posting
    /// would reject them ([`interim::stale_warning`]), and names those who worked and have no row.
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
        out.notices(interim::stale_warning(ctx, doc)?);
        let Some(p) = doc_period(doc)? else {
            return Ok(());
        };
        let env = Env::load(ctx, doc.org)?;
        if typed_amount::has_typed(doc)? {
            out.notices(typed_amount::notices(&env, doc, p)?);
        }
        // A document without rows is not filled yet: neither warning is about it.
        if doc.rows(T_ACCRUALS).is_empty() {
            return Ok(());
        }
        let docs = PayrollDocs::load_from(ctx, &doc.org, p, None)?;
        let piece = PieceRows::read_t(&env, &docs, p, false)?;
        out.notices(piece_rows::waiting_notices(&env, doc, p, &piece)?);
        out.notices(not_accrued::notice(&env, doc, p, (&docs, &piece))?);
        Ok(())
    }

    /// The percent of the revenue without a timesheet ([`piece_rows`]).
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
        out.notices(piece_rows::notices(ctx, doc)?);
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let mut set = MovementSet::new();
        interim::post(ctx, doc, &mut set)?;
        Ok(set)
    }
}

/// Invariants of the first-half accrual (`module_sdk_ledger::typed::DocInvariants`): the month and
/// the date in it, at least one row, employees of the organization, only the salary and the manual
/// kinds, positive amounts, days not negative; then one posted accrual of the first half per month.
/// The document is read as a draft, every field leniently: a malformed month is «no month», and a
/// malformed amount or days is not checked here (the generic checks report it).
impl DocInvariants for SalaryAdvance {
    type Reading = DocDraft<SalaryAdvance>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let f = AdvanceAccrualLine::F;
        let Some(p) = doc.header.period else {
            return Err(Error::field(
                SalaryAdvanceHeader::F.period.name(),
                "Місяць нарахування має формат РРРР-ММ, наприклад 2026-03",
            ));
        };
        if !p.contains(doc.doc.date) {
            errors.push(FieldError::new(
                "date",
                format!(
                    "Дата документа має належати місяцю нарахування ({})",
                    p.label_ua()
                ),
            ));
        }
        let env = Env::load(ctx, doc.doc.org)?;
        let rows = &doc.tables.accruals;
        if rows.is_empty() {
            errors.push(FieldError::new(
                T_ACCRUALS,
                "Немає нарахувань: виконайте розрахунок за першу половину місяця або додайте рядки",
            ));
        }
        for (i, row) in rows.iter().enumerate() {
            if let Some(emp) = row.employee
                && let Some(item) = ctx.catalog_item_opt(&emp.id())?
                && item.org != Some(doc.doc.org)
            {
                errors.push(ACCRUALS.row_error(
                    i,
                    f.employee,
                    format!("працівник «{}» належить іншій організації", item.name),
                ));
            }
            if let Some(k) = row.kind.and_then(|k| env.kinds.get(&k.id()))
                && !matches!(
                    k.method,
                    Method::Salary | Method::PieceWork | Method::Manual
                )
            {
                errors.push(ACCRUALS.row_error(
                    i,
                    f.kind,
                    format!(
                        "«{}» не нараховується за першу половину місяця — лише оплата за окладом, відрядна оплата і види, що вводяться вручну",
                        k.name
                    ),
                ));
            }
            if !doc.malformed_in_row(ACCRUALS, i, f.amount)
                && !row.amount.is_some_and(|a| a.is_positive())
            {
                errors.push(ACCRUALS.row_error(
                    i,
                    f.amount,
                    "сума нарахування має бути більшою за нуль",
                ));
            }
            if row.days.is_some_and(|d| d < 0) {
                errors.push(ACCRUALS.row_error(i, f.days, "кількість днів не може бути від'ємною"));
            }
        }
        errors.extend(final_month::twice(&env, &doc.doc, p)?);
        Error::check(std::mem::take(errors))?;
        let mut filter = DocFilter {
            org: Some(doc.doc.org),
            status: Some(DocStatus::Posted),
            include_deleted: Some(false),
            ..Default::default()
        };
        filter.where_.push(SalaryAdvanceHeader::K.period.eq(&p));
        if let Some(other) = ctx
            .find::<SalaryAdvance>(&filter)?
            .iter()
            .find(|d| d.doc.id != doc.doc.id)
        {
            // saturate: a document without a title shows an empty one
            let title = ctx.document_title(&other.doc.id)?.unwrap_or_default();
            return Err(Error::business(format!(
                "За першу половину місяця {} уже проведено «{title}». Внесіть зміни в той документ або скасуйте його проведення.",
                p.label_ua()
            )));
        }
        Ok(())
    }
}

/// Registers the document type.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.document(SalaryAdvanceType)
        .typed::<SalaryAdvance>()
        .invariants();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_half_ends_on_the_15th() {
        let p: Period = "2026-02".parse().unwrap();
        assert_eq!(
            first_half_end(p),
            NaiveDate::from_ymd_opt(2026, 2, 15).unwrap()
        );
    }
}
