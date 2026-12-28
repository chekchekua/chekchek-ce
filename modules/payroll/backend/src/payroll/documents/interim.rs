//! Separate accrual documents of a month. They accrue their own amounts before the monthly payroll
//! so that the income can be paid on time, with PDFO and military levy withheld on payment (ПКУ
//! пп. 168.1.2, п. 16-1 підрозд. 10 розд. XX):
//!
//! * `hr.vacation`: vacation pay, paid no later than 3 days before the vacation (ст. 21 Закону «Про
//!   відпустки», ст. 115 КЗпП);
//! * `hr.dismissal`: compensation of unused vacation, paid on the day of dismissal (ст. 116 КЗпП);
//! * `hr.vacation_compensation`: compensation of unused vacation without a dismissal (ч. 2, 5
//!   ст. 24 Закону «Про відпустки»: the call-up, the replacement of a part of the vacation);
//! * `payroll.salary_advance`: the salary of the first half of the month (ст. 115 КЗпП: at least
//!   twice a month).
//!
//! Each of them has the table `accruals` (rows like those of the monthly payroll, with months of
//! action) and the table `taxes` (per employee: accrued, PDFO base, PDFO, military levy, to pay).
//! The PSP is not applied here: it is a monthly benefit, so the monthly payroll applies it to the
//! income of the whole month and corrects the withholdings. The exception is a dismissal that
//! accrues the pay of its month: the last payment recalculates the income and the benefit of the
//! month itself (ПКУ пп. 169.4.2 «в», [`retax_last`]). The monthly payroll also charges ESV, by
//! months of action.
//!
//! Postings: Dt expense account (23/91/92/93) Ct 661/663; PDFO Dt 661/663 Ct 641; military levy Dt
//! 661/663 Ct 642. Registers: `payroll.accruals` (each row), `payroll.taxes` (PDFO and military
//! levy for the month of the document).

use std::collections::{HashMap, HashSet};

use module_sdk_ledger::explain::{Explain, Subject};
use module_sdk_ledger::kernel::trace::{Calc, Source, Trace, Val};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::hr::Employee;
use crate::hr::doc_types;
use crate::payroll::calc::deductions::DeductionLine;
use crate::payroll::calc::taxes::{
    BaseOf, IncomeSums, MonthTaxes, base_t, recalculate_last_payment, settlement_split,
};
use crate::payroll::calc::{AccrualRow, T_ACCRUALS, T_DEDUCTIONS, T_TAXES};
use crate::payroll::documents::posting::{employee_cell, post_accrual_rows, post_withholdings};
use crate::payroll::domain::rules;
use crate::payroll::domain::rules::taxes::reasons;
use crate::payroll::explain::taxes as rule;
use crate::payroll::model::catalogs::accrual_kind::{AccrualKindItem, Kinds, Method};
use crate::payroll::model::rates::{Rates, StaffRates};
use module_sdk_ledger::kernel::{Hours, Percent};
use module_sdk_ledger::kinds;
use module_sdk_ledger::typed::{
    AnyDoc, DocFields, DocTotals, FieldSet, Link, Ref, TableId, TypedRow,
};

/// Document type of the first-half salary accrual.
pub const ADVANCE_DOC: &str = "payroll.salary_advance";

/// The header field of `hr` with the kind of the vacation of a `hr.vacation` document.
const VACATION_KIND: &str = "vacationKind";

/// Types of the separate accrual documents.
pub const INTERIM_TYPES: &[&str] = &[
    ADVANCE_DOC,
    doc_types::VACATION,
    doc_types::DISMISSAL,
    doc_types::VACATION_COMPENSATION,
];

/// A row of the read-only table of the computed accruals of a separate accrual document.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct InterimAccrualLine {
    // The person of the row: an employee of a vacation or a dismissal, or a contractor of an act
    // (`payroll.gph_act`). Several documents share this table, so there is no role here (each
    // document sets its own).
    #[field(party(), label = "Працівник", read_only)]
    pub employee: Option<Ref<kinds::Employee>>,
    #[field(label = "Вид нарахування", read_only)]
    pub kind: Option<Ref<AccrualKindItem>>,
    #[field(label = "Період дії", read_only)]
    pub action_period: Option<Period>,
    #[field(label = "З", read_only)]
    pub date_from: Option<chrono::NaiveDate>,
    #[field(label = "По", read_only)]
    pub date_to: Option<chrono::NaiveDate>,
    #[field(label = "Дні", read_only)]
    pub days: Option<i64>,
    #[field(label = "Середньоденна", read_only)]
    pub base: Option<Amount>,
    #[field(label = "Сума", read_only)]
    pub amount: Option<Amount>,
    #[field(label = "Розрахунок", read_only, ctor = text)]
    pub note: Option<String>,
    // How the pay of the month of a dismissal was computed: columns of the dismissal only
    // ([`with_last_payment_tables`]).
    #[field(label = "Норма днів", read_only)]
    pub norm_days: Option<i64>,
    #[field(label = "Ставка", read_only)]
    pub work_rate: Option<crate::payroll::documents::payroll_accrual::model::WorkRate>,
    #[field(label = "Відсоток оплати", read_only, ctor = decimal)]
    pub percent: Option<Percent>,
    #[field(label = "Години", read_only)]
    pub hours: Option<Hours>,
    // Keys that the calculation writes besides the columns of the form (`AccrualRow::to_row`: a row
    // of the payroll) and the payroll reads back (`AccrualRow::from_row`). They are not shown but
    // kept with the row, and declared so that the strict input knows them.
    #[field(no_meta)]
    pub source_doc: Option<Link<module_sdk_ledger::links::Source, AnyDoc>>,
    #[field(no_meta)]
    pub bonus_from: Option<chrono::NaiveDate>,
    #[field(no_meta)]
    pub bonus_to: Option<chrono::NaiveDate>,
    #[field(no_meta)]
    pub exempt: Option<Amount>,
    #[field(no_meta)]
    pub esv_period: Option<Period>,
    #[field(no_meta)]
    pub alimony_base: Option<bool>,
}

/// A row of the withholdings on payment of a separate accrual document.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct InterimTaxLine {
    /// Computed from the field of [`taxes_table`] (`FieldMeta::computed_from`). The person of the
    /// row (an employee or a contractor of an act) has no role, as in
    /// [`InterimAccrualLine::employee`].
    #[field(party(), label = "Працівник", read_only)]
    pub employee: Option<Ref<kinds::Employee>>,
    #[field(label = "Нараховано", read_only, default)]
    pub accrued: Amount,
    #[field(label = "Дохід для ПДФО", read_only, default)]
    pub pdfo_base: Amount,
    /// The social tax benefit of the last payment to a dismissed employee ([`MonthTaxes`]): a
    /// column of the dismissal only ([`with_last_payment_tables`]).
    #[field(label = "ПСП", read_only)]
    pub psp: Option<Amount>,
    #[field(label = "ПДФО", read_only, default)]
    pub pdfo: Amount,
    #[field(label = "База військового збору", read_only, default)]
    pub military_levy_base: Amount,
    #[field(label = "Військовий збір", read_only, default)]
    pub military_levy: Amount,
    /// The deductions under the writs withheld from this payment (the table
    /// `deductions`, [`crate::payroll::calc::deductions::compute_interim`]).
    #[field(label = "Утримання", read_only, default)]
    pub deductions: Amount,
    #[field(label = "До виплати", read_only, default)]
    pub to_pay: Amount,
    /// The ESV on the fee of a civil-law act (`payroll.gph_act`), in the row of its contractor like
    /// the wage ESV of a payroll. It is not shown; the payroll sheet and the payslips read it.
    #[field(no_meta)]
    pub esv: Option<Amount>,
    // What the earlier separate documents of the month took as the bases and withheld, when the
    // last payment recalculates the month ([`MonthTaxes`]).
    #[field(no_meta)]
    pub other_pdfo_base: Option<Amount>,
    #[field(no_meta)]
    pub other_pdfo: Option<Amount>,
    #[field(no_meta)]
    pub other_military_levy_base: Option<Amount>,
    #[field(no_meta)]
    pub other_military_levy: Option<Amount>,
}

/// The totals of a separate accrual document.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct InterimTotals {
    #[field(no_meta, default)]
    pub total: Amount,
    #[field(no_meta, default)]
    pub accrued: Amount,
    #[field(no_meta, default)]
    pub pdfo: Amount,
    #[field(no_meta, default)]
    pub military_levy: Amount,
    #[field(no_meta, default)]
    pub to_pay: Amount,
}

/// The table of the computed accruals.
pub const INTERIM_ACCRUALS: TableId<InterimAccrualLine> = TableId::new(T_ACCRUALS, accruals_label);
/// The table of the withholdings on payment.
pub const INTERIM_TAXES: TableId<InterimTaxLine> = TableId::new(T_TAXES, taxes_label);

fn accruals_label() -> &'static str {
    "Нарахування"
}

fn taxes_label() -> &'static str {
    "Утримання при виплаті"
}

/// Withholdings of one employee in a separate accrual document.
#[derive(Debug, Clone, PartialEq)]
pub struct InterimTaxes {
    pub employee: Id,
    pub accrued: Amount,
    pub pdfo_base: Amount,
    pub pdfo: Amount,
    pub military_levy_base: Amount,
    pub military_levy: Amount,
    /// The deductions under the writs withheld from this payment.
    pub deductions: Amount,
    pub to_pay: Amount,
    /// The recalculation of the month by the last payment to a dismissed employee.
    pub month: Option<MonthTaxes>,
    /// The traces of `pdfoBase`, `militaryLevyBase`, `pdfo`, `militaryLevy` (only while the
    /// recording is on; not compared).
    pub traces: InterimTraces,
}

/// The traces of a row of the withholdings ([`compute_t`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InterimTraces {
    pub pdfo_base: Option<Trace>,
    pub military_levy_base: Option<Trace>,
    pub psp: Option<Trace>,
    pub pdfo: Option<Trace>,
    pub military_levy: Option<Trace>,
}

/// A posted separate accrual document.
#[derive(Debug, Clone, PartialEq)]
pub struct InterimDoc {
    pub id: Id,
    pub doc_type: String,
    pub number: String,
    pub date: chrono::NaiveDate,
    pub rows: Vec<AccrualRow>,
    pub taxes: Vec<InterimTaxes>,
    /// The deductions under the writs withheld from this payment (the table
    /// `deductions`): the monthly payroll withholds only the rest of the month's amount.
    pub deductions: Vec<DeductionLine>,
    /// The vacation kind of a `hr.vacation` document (`vacationKind`), `None` for the other types.
    /// It decides which vacation pay the reserve covers
    /// ([`crate::payroll::closing::payroll_vacation_reserve::charged_to_reserve`]).
    pub vacation_kind: Option<String>,
}

/// The documents of the first half that the offsets among `rows` take back at their places (an
/// offset with days, [`crate::payroll::calc::rows::advance_offsets`]): their pay for time is in the
/// monthly payroll again, so it is no base of a split.
pub(crate) fn offset_with_days(kinds: &Kinds, rows: &[AccrualRow]) -> HashSet<Id> {
    rows.iter()
        .filter(|r| {
            r.from.is_some()
                && kinds
                    .get(&r.kind)
                    .is_some_and(|k| k.method == Method::AdvanceOffset)
        })
        .filter_map(|r| r.source)
        .collect()
}

/// The vacation kind of a `hr.vacation` document, `None` for the other types.
pub fn vacation_kind_of(doc: &Document) -> module_sdk_ledger::Result<Option<String>> {
    // The field of the vacation (`hr`): the code of its kind, read by name until m-hr types it.
    Ok(if doc.doc_type == doc_types::VACATION {
        Some(doc.header.text_of(VACATION_KIND, "Вид відпустки")?)
    } else {
        None
    })
}

/// Month of a separate accrual document: the month of its date.
pub fn month_of(doc: &Document) -> Period {
    Period::of(doc.date)
}

/// The rates for a document's month.
pub fn rates_of<'a>(
    ctx: &'a dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<StaffRates<'a>> {
    StaffRates::of_month(ctx, &doc.org, month_of(doc))
}

/// The recalculation of the month by the last payment to an employee.
struct LastTaxes {
    employee: Id,
    month: MonthTaxes,
    psp: Option<Trace>,
}

fn field(k: usize, name: &str) -> Source {
    Source::field(format!("{T_TAXES}/{k}/{name}"))
}

/// PDFO and military levy of the rows, per employee in the order of the rows. No PSP, except for
/// the employees of `last`, whose month is recalculated by this payment. While `ex` is recording,
/// the result has the traces of the rules `payroll.interim_withholding` (PDFO and the military levy withheld on payment, ПКУ пп. 168.1.1, 168.1.2, 168.1.4, 168.1.5;
/// пп. 1.4 п. 16¹ підрозд. 10 розд. XX) and `payroll.income_bases` (the bases). The rows of the
/// table `accruals` are `rows` in the same order ([`write`]).
fn compute_t(
    kinds: &Kinds,
    rates: &StaffRates<'_>,
    rows: &[AccrualRow],
    last: &[LastTaxes],
    ex: Explain<'_>,
) -> Result<Vec<InterimTaxes>> {
    let mut employees: Vec<Id> = Vec::new();
    for r in rows {
        if !employees.contains(&r.employee) {
            employees.push(r.employee);
        }
    }

    let index: Vec<usize> = (0..rows.len()).collect();
    let mut out = Vec::new();
    for (k, employee) in employees.into_iter().enumerate() {
        let rates = &*rates.of_id(&employee)?;
        let sums = IncomeSums::of_indexed(kinds, rates, rows, &index, &employee)?;
        let base_trace = |of: BaseOf| {
            if !ex.is_on() {
                return None;
            }
            let mut c = ex.calc();
            let b = base_t(&mut c, &sums.terms, rates, of);
            c.finish(rule::INCOME_BASES, &b)
        };
        let last = last.iter().find(|l| l.employee == employee);
        let (pdfo, pdfo_trace) = pdfo_t(rates, k, &sums, last, employee, ex);
        let (military_levy, ml_trace) = military_levy_t(rates, k, &sums, last, ex);
        out.push(InterimTaxes {
            employee,
            accrued: sums.accrued,
            pdfo_base: sums.pdfo_base,
            pdfo,
            military_levy_base: sums.military_levy_base,
            military_levy,
            deductions: Amount::ZERO,
            to_pay: sums.accrued - pdfo - military_levy,
            month: last.map(|l| l.month.clone()),
            traces: InterimTraces {
                pdfo_base: base_trace(BaseOf::Pdfo),
                military_levy_base: base_trace(BaseOf::MilitaryLevy),
                psp: last.and_then(|l| l.psp.clone()),
                pdfo: pdfo_trace,
                military_levy: ml_trace,
            },
        });
    }
    Ok(out)
}

/// `a + b`, without `b` when it is zero.
fn plus(c: &mut Calc, a: &Val, b: &Val) -> Val {
    if b.is_zero() { a.clone() } else { c.add(a, b) }
}

/// The PDFO of the row `k`: of its income without the PSP (the monthly payroll applies it to the
/// income of the month), or, for the last payment, of the income of the month less the PSP and the
/// PDFO withheld earlier in the month. The rest is negative when more was withheld: the payment
/// returns it.
fn pdfo_t(
    rates: &Rates,
    k: usize,
    sums: &IncomeSums,
    last: Option<&LastTaxes>,
    employee: Id,
    ex: Explain<'_>,
) -> (Amount, Option<Trace>) {
    let mut c = ex.calc();
    let own = c.amount("income", sums.pdfo_base, || field(k, "pdfoBase"));
    if let Some(l) = last {
        let earlier = c.amount("otherIncome", l.month.other_pdfo_base, || {
            field(k, "otherPdfoBase")
        });
        let income = plus(&mut c, &own, &earlier);
        let psp = if l.month.psp.is_zero() {
            rules::taxes::zero_t(&mut c)
        } else {
            c.child("psp", l.psp.clone(), l.month.psp)
        };
        let rate = rates.pdfo_rate_t(&mut c, "rate");
        let tax = rules::pdfo_t(&mut c, &income, &psp, &rate);
        let withheld = c.amount("otherPdfo", l.month.other_pdfo, || field(k, "otherPdfo"));
        let left = c.sub_nonzero(&tax, &withheld);
        return (left.amount(), c.finish(rule::INTERIM_WITHHOLDING, &left));
    }

    let psp = rules::taxes::zero_t(&mut c);
    c.note(reasons::INTERIM_NO_PSP);
    let rate = rates.pdfo_rate_t(&mut c, "rate");
    // Дія Сіті: the preferential income at 5 % (ПКУ пп. 170.14¹.2); the separate accrual
    // documents are those of staff records, all of them specialists of a resident
    let tax = match rates.diia_pdfo_rate_t(&mut c, "diiaRate") {
        Some(diia_rate) => {
            let n = sums.diia_rows;
            let pref = c.amount("preferential", sums.diia_base, || {
                Source::rows(T_ACCRUALS, n)
                    .filter("employee", employee)
                    .filter("diiaPreferential", true)
            });
            let general = c.sub_nonzero(&own, &pref);
            rules::pdfo_diia_t(&mut c, &general, &pref, &psp, &rate, &diia_rate)
        }
        None => rules::pdfo_t(&mut c, &own, &psp, &rate),
    };
    (tax.amount(), c.finish(rule::INTERIM_WITHHOLDING, &tax))
}

/// The military levy of the row `k`; for the last payment, that of the month less the levy withheld
/// earlier in it.
fn military_levy_t(
    rates: &Rates,
    k: usize,
    sums: &IncomeSums,
    last: Option<&LastTaxes>,
    ex: Explain<'_>,
) -> (Amount, Option<Trace>) {
    let mut c = ex.calc();
    let own = c.amount("base", sums.military_levy_base, || {
        field(k, "militaryLevyBase")
    });
    let rate = rates.military_levy_rate_t(&mut c, "rate");
    let levy = match last {
        Some(l) => {
            let earlier = c.amount("otherBase", l.month.other_military_levy_base, || {
                field(k, "otherMilitaryLevyBase")
            });
            let base = plus(&mut c, &own, &earlier);
            let levy = rules::military_levy_t(&mut c, &base, &rate);
            let withheld = c.amount("otherMilitaryLevy", l.month.other_military_levy, || {
                field(k, "otherMilitaryLevy")
            });
            c.sub_nonzero(&levy, &withheld)
        }
        None => rules::military_levy_t(&mut c, &own, &rate),
    };
    (levy.amount(), c.finish(rule::INTERIM_WITHHOLDING, &levy))
}

/// Attaches the traces of [`compute_t`] to the fields of the `taxes` rows.
pub fn put_traces(ex: Explain<'_>, taxes: &[InterimTaxes]) {
    if !ex.is_on() {
        return;
    }
    for (k, t) in taxes.iter().enumerate() {
        let tr = &t.traces;
        let f = InterimTaxLine::F;
        for (name, trace) in [
            (f.pdfo_base.name(), &tr.pdfo_base),
            (f.military_levy_base.name(), &tr.military_levy_base),
            (f.psp.name(), &tr.psp),
            (f.pdfo.name(), &tr.pdfo),
            (f.military_levy.name(), &tr.military_levy),
        ] {
            ex.put(|| Subject::cell(T_TAXES, k, name), trace.clone());
        }
    }
}

/// Writes the accrual rows, the withholdings and the totals into a document.
pub fn write(doc: &mut Document, rows: &[AccrualRow], taxes: &[InterimTaxes]) {
    doc.tables.insert(
        T_ACCRUALS.to_string(),
        rows.iter().map(AccrualRow::to_row).collect(),
    );
    let f = InterimTaxLine::F;
    let mut table = Vec::new();
    let (mut accrued, mut pdfo, mut ml, mut to_pay) =
        (Amount::ZERO, Amount::ZERO, Amount::ZERO, Amount::ZERO);
    for t in taxes {
        // A fresh row gets every value written, zeros included.
        let mut r = Row::new();
        r.write(f.employee, Ref::new(t.employee));
        r.write(f.accrued, t.accrued);
        r.write(f.pdfo_base, t.pdfo_base);
        r.write(f.pdfo, t.pdfo);
        r.write(f.military_levy_base, t.military_levy_base);
        r.write(f.military_levy, t.military_levy);
        // Only a payment with deductions gets the column; the rows of the others stay as they are.
        if !t.deductions.is_zero() {
            r.write(f.deductions, t.deductions);
        }
        r.write(f.to_pay, t.to_pay);
        if let Some(m) = &t.month {
            r.write(f.psp, m.psp);
            r.write(f.other_pdfo_base, m.other_pdfo_base);
            r.write(f.other_pdfo, m.other_pdfo);
            r.write(f.other_military_levy_base, m.other_military_levy_base);
            r.write(f.other_military_levy, m.other_military_levy);
        }
        table.push(r);
        accrued += t.accrued;
        pdfo += t.pdfo;
        ml += t.military_levy;
        to_pay += t.to_pay;
    }
    doc.tables.insert(INTERIM_TAXES.name().to_string(), table);

    let t = InterimTotals::F;
    doc.totals = Row::new();
    doc.totals.write(t.total, accrued);
    doc.totals.write(t.accrued, accrued);
    doc.totals.write(t.pdfo, pdfo);
    doc.totals.write(t.military_levy, ml);
    doc.totals.write(t.to_pay, to_pay);
}

/// Removes the accrual tables and totals (nothing to accrue).
pub fn clear(doc: &mut Document) {
    write(doc, &[], &[]);
    write_deductions(doc, &[]);
}

/// Writes the payment's `deductions` table. With no deductions, a document that has the table keeps
/// it empty (a type that declares it: its draft carries every declared table), and a document
/// without it (one stored before the table was declared) does not get it.
pub fn write_deductions(doc: &mut Document, lines: &[DeductionLine]) {
    if lines.is_empty() {
        if let Some(t) = doc.tables.get_mut(T_DEDUCTIONS) {
            t.clear();
        }
    } else {
        doc.tables.insert(
            T_DEDUCTIONS.to_string(),
            lines.iter().map(DeductionLine::to_row).collect(),
        );
    }
}

/// The deductions stored in a document (the table `deductions`).
pub fn stored_deductions(doc: &Document) -> Result<Vec<DeductionLine>> {
    let mut out = Vec::new();
    for r in doc.rows(T_DEDUCTIONS) {
        if let Some(l) = DeductionLine::from_row(r)? {
            out.push(l);
        }
    }
    Ok(out)
}

/// Lowers the payable of each employee by the deductions withheld from him.
pub fn apply_deductions(taxes: &mut [InterimTaxes], lines: &[DeductionLine]) {
    for t in taxes.iter_mut() {
        let withheld: Amount = lines
            .iter()
            .filter(|l| l.employee == t.employee)
            .map(|l| l.withheld)
            .sum();
        t.deductions += withheld;
        t.to_pay -= withheld;
    }
}

/// Withholdings stored in a document.
pub fn stored_taxes(doc: &Document) -> Result<Vec<InterimTaxes>> {
    let mut out = Vec::new();
    for t in doc.table_draft(INTERIM_TAXES).strict()? {
        let Some(employee) = t.employee else {
            continue;
        };
        let amount = Option::unwrap_or_default;
        out.push(InterimTaxes {
            employee: employee.id(),
            accrued: amount(t.accrued),
            pdfo_base: amount(t.pdfo_base),
            pdfo: amount(t.pdfo),
            military_levy_base: amount(t.military_levy_base),
            military_levy: amount(t.military_levy),
            deductions: amount(t.deductions),
            to_pay: amount(t.to_pay),
            // The payment that recalculates the month writes the benefit even when it is zero.
            month: t.psp.map(|psp| MonthTaxes {
                psp,
                other_pdfo_base: amount(t.other_pdfo_base),
                other_pdfo: amount(t.other_pdfo),
                other_military_levy_base: amount(t.other_military_levy_base),
                other_military_levy: amount(t.other_military_levy),
            }),
            traces: InterimTraces::default(),
        });
    }
    Ok(out)
}

/// Typed view of a separate accrual document.
pub fn read(doc: &Document) -> Result<InterimDoc> {
    let month = month_of(doc);
    Ok(InterimDoc {
        id: doc.id,
        doc_type: doc.doc_type.clone(),
        number: doc.number.clone(),
        date: doc.date,
        rows: crate::payroll::calc::accrual_rows(doc, month)?,
        taxes: stored_taxes(doc)?,
        deductions: stored_deductions(doc)?,
        vacation_kind: vacation_kind_of(doc)?,
    })
}

/// Posted separate accrual documents of an organization dated in a month (only the types
/// registered in the application).
pub fn load_month(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    p: Period,
) -> Result<Vec<InterimDoc>> {
    // Reads the documents of each type dated in the month through the index of the journal.
    let mut docs = Vec::new();
    for t in INTERIM_TYPES
        .iter()
        .filter(|t| ctx.app().document_meta(t).is_some())
    {
        docs.extend(ctx.documents_of_period(org, t, p.first_day(), p.last_day())?);
    }
    docs.sort_by_key(|d| (d.date, d.seq, d.id));
    docs.iter()
        .map(read)
        .filter(|d| match d {
            Ok(d) => !d.rows.is_empty(),
            // The error passes on to `collect`, which returns it.
            Err(_) => true,
        })
        .collect()
}

/// Recomputes the withholdings of the stored rows and writes them (used by `fill`).
pub fn retax(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
    rows: &[AccrualRow],
) -> Result<()> {
    retax_with(ctx, doc, rows, None)
}

/// [`retax`] for the last payment to the dismissed employee `emp`: it recalculates the income of
/// the month with the social tax benefit (ПКУ пп. 169.4.2 «в»).
pub(crate) fn retax_last(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
    rows: &[AccrualRow],
    emp: &Employee,
) -> Result<()> {
    retax_with(ctx, doc, rows, Some(emp))
}

fn retax_with(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
    rows: &[AccrualRow],
    last: Option<&Employee>,
) -> Result<()> {
    let kinds = Kinds::load(ctx)?;
    let rates = rates_of(ctx, doc)?;
    let mut rows = rows.to_vec();
    // A back-dated wage counts in the ESV base of the document's month.
    crate::payroll::calc::assign_esv_months(ctx, &doc.org, &kinds, &mut rows, month_of(doc))?;
    let last = match last {
        Some(emp) => {
            // The income of the month counts the rows of this document.
            doc.tables.insert(
                T_ACCRUALS.to_string(),
                rows.iter().map(AccrualRow::to_row).collect(),
            );
            recalculate_last_payment(ctx, doc, emp, month_of(doc))?.map(|l| LastTaxes {
                employee: emp.id,
                month: l.month,
                psp: l.psp,
            })
        }
        None => None,
    };
    let mut taxes = compute_t(&kinds, &rates, &rows, last.as_slice(), ctx.explain())?;
    // Deductions under the writs are withheld from this payment (ст. 69 ч. 1, ст. 70 ч. 3 Закону
    // № 1404-VIII), and from the first half of the month too, which is a separate payment of wages
    // (ст. 115 КЗпП): `rules::PAYMENT_DEDUCTIONS`.
    let lines = if doc.doc_type == ADVANCE_DOC && !rules::PAYMENT_DEDUCTIONS.from_first_half() {
        Vec::new()
    } else {
        crate::payroll::calc::deductions::compute_interim(ctx, doc, &kinds, &rates, &rows, &taxes)?
    };
    apply_deductions(&mut taxes, &lines);
    write(doc, &rows, &taxes);
    write_deductions(doc, &lines);
    put_traces(ctx.explain(), &taxes);
    crate::payroll::calc::deductions::put_traces(ctx.explain(), &lines);
    let employees: Vec<Id> = taxes.iter().map(|t| t.employee).collect();
    crate::payroll::calc::deductions::put_interim_total_traces(ctx.explain(), &employees, &lines);
    Ok(())
}

/// Why a separate accrual document is not posted while its stored PDFO and military levy do not
/// match its stored rows ([`taxes_stale`]). Posting rejects it with this text, and the open
/// document warns with it before «Провести» ([`stale_warning`]).
pub const STALE_TAXES: &str = "ПДФО і військовий збір у документі не відповідають нарахуванням. Перерахуйте документ і запишіть його.";

/// Whether the stored withholdings of `d` do not match its stored rows (using the stored
/// deductions): the shared rule of [`post`] and [`stale_warning`].
fn taxes_stale(kinds: &Kinds, rates: &StaffRates<'_>, d: &InterimDoc) -> Result<bool> {
    let last: Vec<LastTaxes> = d
        .taxes
        .iter()
        .filter_map(|t| {
            Some(LastTaxes {
                employee: t.employee,
                month: t.month.clone()?,
                psp: None,
            })
        })
        .collect();
    let mut fresh = compute_t(kinds, rates, &d.rows, &last, Explain::OFF)?;
    apply_deductions(&mut fresh, &d.deductions);
    Ok(fresh != d.taxes)
}

/// The warning for a stored separate accrual document that posting would reject ([`STALE_TAXES`]).
/// A change of the data after it was saved (the status of a resident of Дія Сіті lost in the middle
/// of the month, a new rate) left its withholdings behind its rows, so the accountant recalculates
/// and saves it. A recalculated document (`doc.recalculate`, the save) has no warning.
pub fn stale_warning(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<module_sdk_ledger::notice::Notice>> {
    let d = read(doc)?;
    if d.rows.is_empty() {
        return Ok(None);
    }
    // Loads only the kinds of the rows, by id (the reads of the form are bounded); the withholdings
    // of the rows look up nothing else.
    let kinds = Kinds::of_ids(ctx, d.rows.iter().map(|r| &r.kind))?;
    let rates = rates_of(ctx, doc)?;
    Ok(taxes_stale(&kinds, &rates, &d)?.then(|| {
        Notice::new(
            crate::payroll::rules::notices::PayrollDocNotice::InterimTaxesStale,
            STALE_TAXES,
        )
    }))
}

/// Movements of a separate accrual document: accruals, PDFO and military levy.
pub fn post(ctx: &PostingCtx<'_>, doc: &Document, set: &mut MovementSet) -> Result<()> {
    let d = read(doc)?;
    if d.rows.is_empty() {
        return Ok(());
    }
    let kinds = Kinds::load(ctx)?;
    let rates = rates_of(ctx, doc)?;
    if taxes_stale(&kinds, &rates, &d)? {
        return Err(Error::business(STALE_TAXES));
    }

    let chart = ctx.chart()?;
    // The entries name the cells they took the amounts from (`explains`): the amount of a row, the
    // PDFO and the military levy of an employee.
    let cells = crate::payroll::calc::accrual_cells(doc, month_of(doc))?;
    let mut employees: HashMap<Id, Employee> = post_accrual_rows(
        ctx,
        &chart,
        &kinds,
        &d.rows,
        &cells,
        d.vacation_kind.as_deref(),
        set,
    )?
    .into_iter()
    .map(|(id, places)| (id, places.into_employee()))
    .collect();
    // The vacation pay of the Chornobyl leave is compensated from the State Budget: Дт 377
    // [орган ПФУ] Кт 718 in the period of the expense.
    if d.vacation_kind.as_deref()
        == Some(crate::payroll::closing::payroll_vacation_reserve::CHORNOBYL_KIND)
    {
        for r in &d.rows {
            if let std::collections::hash_map::Entry::Vacant(e) = employees.entry(r.employee) {
                e.insert(Employee::load(ctx, &r.employee)?);
            }
            let name = &employees[&r.employee].name;
            if let Some(e) =
                crate::payroll::closing::payroll_vacation_reserve::chornobyl_compensation_entry(
                    ctx,
                    &chart,
                    r.amount,
                    format!(
                        "Компенсація з бюджету «чорнобильської» відпустки: {name} за {}",
                        r.action.label_ua()
                    ),
                )?
            {
                set.entry(e);
            }
        }
    }

    let month = month_of(doc);
    for t in &d.taxes {
        if let std::collections::hash_map::Entry::Vacant(e) = employees.entry(t.employee) {
            e.insert(Employee::load(ctx, &t.employee)?);
        }
        let emp = &employees[&t.employee];
        let rates = &*rates.of(emp)?;
        // The PDFO and the military levy by income feature.
        let parts = crate::payroll::calc::taxes::tax_parts(
            &kinds,
            &crate::payroll::calc::taxes::PartRates::of(rates, emp),
            &d.rows,
            &emp.id,
            t.pdfo,
            t.military_levy,
        )?;
        // Only the last payment applies the benefit ([`retax_last`]).
        let psp = match &t.month {
            Some(month) => month.psp,
            None => Amount::ZERO,
        };
        for m in crate::payroll::documents::posting::part_movements(
            emp.id,
            month,
            &parts,
            t.pdfo_base - psp,
            t.military_levy_base,
        ) {
            set.movement(m);
        }
        let split = settlement_split(
            &kinds,
            &d.rows,
            &emp.id,
            t.pdfo,
            t.military_levy,
            crate::payroll::calc::taxes::diia_split_rates(rates, emp),
        )?;
        let f = InterimTaxLine::F;
        let cells = [
            employee_cell(doc, T_TAXES, t.employee, f.pdfo.name(), t.pdfo)?,
            employee_cell(
                doc,
                T_TAXES,
                t.employee,
                f.military_levy.name(),
                t.military_levy,
            )?,
        ];
        post_withholdings(ctx, &chart, emp.id, &emp.name, &split, month, cells, set)?;
    }
    // Дт 661 Кт 685 of the deductions withheld from this payment and their movements
    crate::payroll::calc::deductions::post_interim(ctx, &chart, doc, month, set)?;
    Ok(())
}

/// Adds the read-only tables of the computed accruals, withholdings and deductions to a document
/// form: a vacation, a dismissal or a compensation of a vacation, the separate payments that
/// withhold under the writs. The first half of the month declares the deductions itself.
pub fn with_tables(meta: DocumentTypeMeta) -> DocumentTypeMeta {
    let [accruals, taxes] = tables();
    meta.table(accruals).table(taxes).table(deductions_table())
}

/// [`with_tables`] of the last payment to a dismissed employee: the columns of the salary rows, and
/// the social tax benefit in the taxes, because it recalculates the month ([`retax_last`]).
pub fn with_last_payment_tables(meta: DocumentTypeMeta) -> DocumentTypeMeta {
    let base = InterimAccrualLine::F.base.name();
    let mut accruals = TableMeta::of(INTERIM_ACCRUALS, INTERIM_ACCRUALS.label());
    for f in accruals.fields.iter_mut().filter(|f| f.name == base) {
        f.label = "Оклад / середньоденна".to_string();
    }
    meta.table(accruals)
        .table(taxes_table_of("employee", true))
        .table(deductions_table())
}

/// The read-only table of the deductions withheld from a separate payment. It has the columns of
/// the payroll's table without the debts of the past months: the payment withholds only what is due
/// from it, and the monthly payroll the rest.
pub fn deductions_table() -> TableMeta {
    use crate::payroll::documents::payroll_accrual::model::DeductionLineRow;
    let f = DeductionLineRow::F;
    let skip = [
        f.carried.name(),
        f.remaining.name(),
        f.interim_withheld.name(),
    ];
    let fields = DeductionLineRow::field_metas()
        .into_iter()
        .filter(|m| !skip.contains(&m.name.as_str()))
        .map(|mut m| {
            if m.name == f.due.name() {
                m.label = "Належить утримати".to_string();
            }
            m
        })
        .collect();
    TableMeta::new(T_DEDUCTIONS, "Утримання", fields)
}

fn tables() -> [TableMeta; 2] {
    [accruals_table(), taxes_table("employee")]
}

/// The read-only table of the computed accruals.
pub fn accruals_table() -> TableMeta {
    let f = InterimAccrualLine::F;
    let last_payment = [
        f.norm_days.name(),
        f.work_rate.name(),
        f.percent.name(),
        f.hours.name(),
    ];
    let fields = InterimAccrualLine::field_metas()
        .into_iter()
        .filter(|m| !last_payment.contains(&m.name.as_str()))
        .collect();
    TableMeta::new(INTERIM_ACCRUALS.name(), INTERIM_ACCRUALS.label(), fields)
        .service_keys_of::<InterimAccrualLine>()
}

/// The withholdings table. `employees_from` is the field its employees are computed from (the
/// header `employee` of a vacation or an act, `accruals.employee` of the first half of the month).
/// A payment entered «на підставі» the document pays them, so while it is posted the accountant
/// cannot change that field (`FieldMeta::computed_from`).
pub fn taxes_table(employees_from: &str) -> TableMeta {
    taxes_table_of(employees_from, false)
}

fn taxes_table_of(employees_from: &str, last_payment: bool) -> TableMeta {
    let employee = InterimTaxLine::F.employee.name();
    let psp = InterimTaxLine::F.psp.name();
    let fields = InterimTaxLine::field_metas()
        .into_iter()
        .filter(|f| last_payment || f.name != psp)
        .map(|f| {
            if f.name == employee {
                f.computed_from(&[employees_from])
            } else {
                f
            }
        })
        .collect();
    TableMeta::new(INTERIM_TAXES.name(), INTERIM_TAXES.label(), fields)
        .service_keys_of::<InterimTaxLine>()
}
