//! Step 7 of the month: the PSP, PDFO and military levy on the month's income and the ESV by months
//! of action, aggregated per natural person within the organization. Also the annual non-taxable
//! limits (п. 165.1 ПКУ) and the split of the taxes of a payment by settlement account.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use module_sdk_ledger::kernel::trace::{Calc, DocRef, Reason, Source, Trace, Val};
use module_sdk_ledger::kernel::{Percent, Rounding};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, TypedRow};

use crate::hr::{Employee, PersonInfo, Timeline};
use crate::payroll::calc::deductions::{self, PayrollMonth};
use crate::payroll::calc::esv::EsvLine;
use crate::payroll::calc::premiums;
use crate::payroll::calc::vacation_storno::is_storno;
use crate::payroll::calc::{AccrualRow, Env, T_ACCRUALS, T_TAXES};
use crate::payroll::documents::payroll_accrual::model::AccrualLine;
use crate::payroll::domain::rules;
use crate::payroll::domain::rules::taxes::{reasons, zero_t};
use crate::payroll::explain::taxes as rule;
use crate::payroll::model::catalogs::accrual_kind::{AccrualKind, ExemptRule, Kinds, kind_codes};
use crate::payroll::model::norms as payroll_norms;
use crate::payroll::model::rates::{self, Rates, ReliefKind, deduction_limits, esv_relief};
use crate::payroll::registers::payroll_accruals::{employee_facts_from, history_bound};

mod contribution;
mod last_payment;
mod psp;
mod records;
mod withheld;
mod write;

use contribution::Contributions;
pub use last_payment::MonthTaxes;
pub(crate) use last_payment::recalculate as recalculate_last_payment;
use records::TaxMonth;
use write::net_pay_trace;
pub use write::{put_traces, write_taxes};

/// Taxes of one employee in the document.
#[derive(Debug, Clone, PartialEq)]
pub struct EmployeeTaxes {
    pub employee: Id,
    /// The employee's row number in the table `taxes` (for the sources of the traces).
    pub row: usize,
    /// Accrued by this document and payable through 661/663.
    pub accrued: Amount,
    /// Accrued in the month by separate documents (vacation pay, compensation of unused
    /// vacation, first-half salary).
    pub other_accrued: Amount,
    /// Taxable income already received (additional benefit), not payable.
    pub benefit: Amount,
    /// PDFO base for the whole month (including the separate documents).
    pub pdfo_base: Amount,
    /// Part of the month's PDFO base accrued by this document.
    pub own_pdfo_base: Amount,
    /// Military levy base of the whole month.
    pub military_levy_base: Amount,
    /// Part of the month's military levy base accrued by this document.
    pub own_military_levy_base: Amount,
    pub psp: Amount,
    /// Part of `psp` the last payment to a dismissed employee applied, in its own PDFO base.
    pub other_psp: Amount,
    /// Kind of the social tax benefit applied (`module_sdk_ledger::core_catalogs::PSP_KINDS`).
    pub psp_kind: String,
    /// PDFO and military levy withheld by the separate documents of the month.
    pub other_pdfo: Amount,
    pub other_military_levy: Amount,
    /// PDFO and military levy of this document: the month's tax minus what was withheld.
    pub pdfo: Amount,
    pub military_levy: Amount,
    pub esv: Amount,
    /// Deductions withheld by this document (alimony, writs, trade union dues, loans).
    pub deductions: Amount,
    /// The part of the vacation pay storno debt above 20 % of the wages to pay (ч. 1 ст. 128 КЗпП):
    /// it is not withheld but paid out, and it stays on the debit of 661.
    pub storno_unwithheld: Amount,
    pub to_pay: Amount,
    /// The traces of the row's numbers (only while recording is on).
    pub traces: TaxTraces,
}

/// The traces of the fields of a row of the `taxes` table ([`put_traces`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TaxTraces {
    pub pdfo_base: Option<Trace>,
    pub psp: Option<Trace>,
    pub pdfo: Option<Trace>,
    pub military_levy: Option<Trace>,
    pub to_pay: Option<Trace>,
}

/// Where a row in the bases comes from: the table `accruals` of the document being computed, or
/// another document (a separate accrual document of the month).
#[derive(Debug, Clone, PartialEq)]
pub enum TermSource {
    Row(usize),
    Doc(DocRef),
}

impl TermSource {
    /// The source of a field of the row.
    pub fn source(&self, field: &str) -> Source {
        match self {
            TermSource::Row(i) => Source::field(format!("{T_ACCRUALS}/{i}/{field}")),
            TermSource::Doc(d) => Source::document(d.clone()),
        }
    }
}

/// One accrual row in the PDFO and military levy bases ([`IncomeSums::terms`]): what
/// [`IncomeSums::add_term`] decided for it, so that the trace of a base lists the rows of the sum.
#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "which bases an accrual enters (natural, per diem, PDFO, military levy): independent attributes of its kind, read by name"
)]
pub struct BaseTerm {
    pub src: TermSource,
    pub amount: Amount,
    pub exempt: Amount,
    /// Grossed up by the natural coefficient (п. 164.5 ПКУ).
    pub natural: bool,
    /// The per diem above the norm (`per_diem_excess`).
    pub per_diem: bool,
    pub pdfo: bool,
    pub military_levy: bool,
}

/// Which base [`base_t`] sums.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaseOf {
    Pdfo,
    MilitaryLevy,
}

/// The PDFO or military levy base of the terms (an employee's rows) as a trace value of
/// `payroll.income_bases`:
/// `sum(accrued − exempt, grossed up by the natural coefficient where the kind says so)`. It
/// follows the same rules as [`IncomeSums::add_term`], so the sum is the base.
pub fn base_t(c: &mut Calc, terms: &[BaseTerm], rates: &Rates, of: BaseOf) -> Val {
    let mut vals = Vec::new();
    for t in terms.iter().filter(|t| match of {
        BaseOf::Pdfo => t.pdfo,
        BaseOf::MilitaryLevy => t.military_levy,
    }) {
        let accrued = c.amount("accrued", t.amount, || t.src.source("amount"));
        let taxable = if t.exempt.is_zero() {
            accrued
        } else {
            let exempt = c.amount("exempt", t.exempt, || t.src.source("exempt"));
            let v = c.sub(&accrued, &exempt);
            c.because(v, || {
                Reason::new(reasons::ANNUAL_EXEMPT).param("exempt", &exempt)
            })
        };
        let grossed = if t.natural && (of == BaseOf::Pdfo || rates.military_levy_natural) {
            if t.per_diem {
                let mut n = c.nested();
                let r = rates.pdfo_rate_t(&mut n, "pdfoRate");
                let g = rules::natural_base_t(&mut n, &taxable, &r);
                let trace = n.finish(rule::PER_DIEM_EXCESS, &g);
                c.child("perDiemExcess", trace, &g)
            } else {
                let r = rates.pdfo_rate_t(c, "pdfoRate");
                rules::natural_base_t(c, &taxable, &r)
            }
        } else {
            if t.natural {
                c.note(reasons::MILITARY_LEVY_NO_COEFFICIENT);
            }
            taxable
        };
        vals.push(grossed);
    }
    match vals.len() {
        0 => zero_t(c),
        1 => vals.remove(0),
        _ => c.sum(&vals),
    }
}

/// Income of accrual rows by tax base.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IncomeSums {
    /// Payable through 661/663.
    pub accrued: Amount,
    /// Tax-only income (additional benefit).
    pub benefit: Amount,
    /// PDFO base (non-cash income grossed up by the natural coefficient).
    pub pdfo_base: Amount,
    /// Wage-type income for the PSP limit.
    pub psp_income: Amount,
    pub military_levy_base: Amount,
    /// ESV-able accruals by months of action.
    pub esv: BTreeMap<Period, Amount>,
    /// Income in the alimony base (Перелік № 146).
    pub alimony_base: Amount,
    /// The part of the PDFO base that is preferential Дія Сіті income
    /// ([`AccrualKind::diia_preferential`]), taxed at 5 % when the organization applies the regime
    /// in the month.
    pub diia_base: Amount,
    /// Дія Сіті preferential part of `esv` by months of action.
    pub diia_esv: BTreeMap<Period, Amount>,
    /// The months of action in `esv` that have грошове забезпечення
    /// ([`AccrualKind::military_pay`]): the maximum ESV base of the person's month is that of the
    /// military pay.
    pub military_esv: BTreeSet<Period>,
    /// The number of rows in `diia_base`.
    pub diia_rows: usize,
    /// The number of `esv` rows by month of action.
    pub esv_rows: BTreeMap<Period, usize>,
    /// The rows of the PDFO and military levy bases, for their traces ([`base_t`]). It holds only
    /// rows added with their place ([`IncomeSums::add_term`]).
    pub terms: Vec<BaseTerm>,
}

impl IncomeSums {
    pub fn add(&mut self, k: &AccrualKind, r: &AccrualRow, rates: &Rates) {
        self.add_term(k, r, rates, None);
    }

    /// Like [`IncomeSums::add`], but also keeps the row as a term of the bases at `src`.
    pub fn add_term(
        &mut self,
        k: &AccrualKind,
        r: &AccrualRow,
        rates: &Rates,
        src: Option<TermSource>,
    ) {
        if let Some(src) = src
            && (k.pdfo || k.military_levy)
        {
            self.terms.push(BaseTerm {
                src,
                amount: r.amount,
                exempt: r.exempt,
                natural: k.natural,
                per_diem: k.code == kind_codes::PER_DIEM_EXCESS,
                pdfo: k.pdfo,
                military_levy: k.military_levy,
            });
        }
        if k.tax_only {
            self.benefit += r.amount;
        } else {
            self.accrued += r.amount;
        }
        // The part exempt within the annual limit is not in the PDFO and military levy bases (ПКУ
        // пп. 170.7.3; п. 16-1 підрозд. 10 розд. XX). The bases come from the single term of the
        // row.
        let taxable = r.amount - r.exempt;
        let term = row_term(k, r, &PartRates::general(rates));
        if k.pdfo {
            self.pdfo_base += term.pdfo_base;
            if k.diia_preferential {
                self.diia_base += term.pdfo_base;
                self.diia_rows += 1;
            }
            // The social tax benefit applies to wage-type income only (ПКУ п. 169.1).
            if !k.tax_only && k.psp_income {
                self.psp_income += taxable;
            }
        }
        if k.military_levy {
            // The natural coefficient of п. 164.5 ПКУ is derived from the PDFO rate; it applies to
            // the military levy only when the legal norm says so.
            self.military_levy_base += term.ml_base;
        }
        if k.esv {
            let month = r.esv_period();
            *self.esv.entry(month).or_insert(Amount::ZERO) += r.amount;
            *self.esv_rows.entry(month).or_insert(0) += 1;
            if k.diia_preferential {
                *self.diia_esv.entry(month).or_insert(Amount::ZERO) += r.amount;
            }
            if k.military_pay {
                self.military_esv.insert(month);
            }
        }
        // saturate: a row without its own flag takes the flag of its accrual kind
        if r.alimony_base.unwrap_or(k.alimony_base) && !k.tax_only {
            self.alimony_base += r.amount;
        }
    }

    /// Sums of one employee's rows.
    pub fn of(
        kinds: &Kinds,
        rates: &Rates,
        rows: &[AccrualRow],
        employee: &Id,
    ) -> Result<IncomeSums> {
        let mut out = IncomeSums::default();
        for r in rows.iter().filter(|r| &r.employee == employee) {
            out.add(kinds.require(&r.kind)?, r, rates);
        }
        Ok(out)
    }

    /// [`IncomeSums::of`] with the base terms: `index[i]` is the number of `rows[i]` in the
    /// document's `accruals` table.
    pub fn of_indexed(
        kinds: &Kinds,
        rates: &Rates,
        rows: &[AccrualRow],
        index: &[usize],
        employee: &Id,
    ) -> Result<IncomeSums> {
        let mut out = IncomeSums::default();
        for (i, r) in rows
            .iter()
            .enumerate()
            .filter(|(_, r)| &r.employee == employee)
        {
            // saturate: in the source of a trace, a row beyond the index of the source rows names
            // its own position
            let at = index.get(i).copied().unwrap_or(i);
            out.add_term(kinds.require(&r.kind)?, r, rates, Some(TermSource::Row(at)));
        }
        Ok(out)
    }
}

/// The numbers of the `accruals` rows that [`accrual_rows`] reads, in its order.
pub fn accrual_row_index(doc: &Document, p: Period) -> Result<Vec<usize>> {
    let mut out = Vec::new();
    for (i, r) in doc.rows(T_ACCRUALS).iter().enumerate() {
        if AccrualRow::from_row(r, p)?.is_some() {
            out.push(i);
        }
    }
    Ok(out)
}

/// Taxes of a document.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TaxResult {
    pub employees: Vec<EmployeeTaxes>,
    pub esv: Vec<EsvLine>,
    pub deductions: Vec<crate::payroll::calc::deductions::DeductionLine>,
    /// The vacation pay storno debts ([`StornoDebt`]).
    pub storno: Vec<StornoDebt>,
}

/// An employee's debt after the storno of the vacation pay for the days granted in advance (the
/// storno less the ПДФО and ВЗ it removed). It is withheld from the final settlement within the
/// limit of ч. 1 ст. 128 КЗпП (20 % of the wages to pay, less the other deductions of the payment);
/// the rest is paid out and stays on the debit of 661.
#[derive(Debug, Clone, PartialEq)]
pub struct StornoDebt {
    pub employee: Id,
    /// The storno of the vacation pay (positive).
    pub storno: Amount,
    /// The storno less the taxes it removed.
    pub debt: Amount,
    /// The wages to pay without the storno (the base of the limit).
    pub net: Amount,
    /// 20 % of `net` less the other deductions.
    pub limit: Amount,
    pub withheld: Amount,
    pub unwithheld: Amount,
}

/// Whether the employee counts as having worked the whole month for the ESV minimum base: «у разі
/// перебування у трудових відносинах … повний календарний місяць **або** відпрацювання всіх робочих
/// днів звітного місяця» (Інструкція № 449, розд. III п. 2 пп. 6), that is, employed on every
/// calendar day, or on every working day of the month by the employee's work schedule (hired on the
/// first working day, dismissed on the last one). No absence ends the employment, so none makes the
/// month incomplete: leave without pay, child care leave, suspension, mobilization, sick leave or
/// maternity leave, whose benefit is part of the base of its months (ЗІР 201.04 № 39798). A month
/// without any base has no ESV at all.
pub fn full_month(env: &Env<'_>, emp: &Employee, tl: &Timeline, p: Period) -> Result<bool> {
    Ok(tl.employed_throughout(p.first_day(), p.last_day()) || all_working_days(env, emp, tl, p)?)
}

/// Whether the employee is employed on every working day of month `p` by the schedule (and the
/// month has a working day).
fn all_working_days(env: &Env<'_>, emp: &Employee, tl: &Timeline, p: Period) -> Result<bool> {
    let sch = env.schedules(&emp.id)?;
    let mut any = false;
    for d in crate::hr::days(p.first_day(), p.last_day()) {
        if sch.day(&env.cal, emp, tl, d).is_working() {
            if !tl.is_employed_on(d) {
                return Ok(false);
            }
            any = true;
        }
    }
    Ok(any)
}

/// Whether the minimum ESV base applies to a record in a month (ч. 5 ст. 8 Закону № 2464-VI): only
/// at the main place of work, not for a person with a disability (ч. 13 ст. 8), not for an exempted
/// record, not for a contract with non-fixed working hours (абз. 4 ч. 5 ст. 8 Закону № 2464-VI),
/// and only for a full month in employment.
pub fn esv_minimum_applies(
    env: &Env<'_>,
    emp: &Employee,
    person: &PersonInfo,
    tl: &Timeline,
    a: Period,
) -> Result<bool> {
    Ok(esv_minimum_refusal(env, emp, person, tl, a)?.is_none())
}

/// Why the minimum ESV base does not apply to a record in a month ([`esv_minimum_applies`]): the
/// reason code for the trace, `None` if it applies.
pub fn esv_minimum_refusal(
    env: &Env<'_>,
    emp: &Employee,
    person: &PersonInfo,
    tl: &Timeline,
    a: Period,
) -> Result<Option<&'static str>> {
    Ok(if !emp.is_main() {
        Some(reasons::ESV_MIN_NOT_MAIN_PLACE)
    } else if emp.esv_min_exempt {
        Some(reasons::ESV_MIN_EXEMPT)
    } else if emp.nonfixed_hours() {
        Some(reasons::ESV_MIN_NONFIXED_HOURS)
    } else if person.disabled_on(emp, a.last_day()) {
        Some(reasons::ESV_MIN_DISABLED)
    } else if esv_relief(env.ctx, &env.org, a)?.is_some_and(|r| r.kind == ReliefKind::Society) {
        Some(reasons::ESV_MIN_SOCIETY)
    } else if !full_month(env, emp, tl, a)? {
        Some(reasons::ESV_MIN_INCOMPLETE_MONTH)
    } else {
        None
    })
}

pub(crate) fn employees_in_order(rows: &[AccrualRow]) -> Vec<Id> {
    let mut seen = BTreeSet::new();
    rows.iter()
        .filter(|r| seen.insert(r.employee))
        .map(|r| r.employee)
        .collect()
}

/// The month in whose social tax benefit income limit an accrual counts (ПКУ пп. 169.4.1). Income
/// «нарахований … протягом звітного податкового місяця» (абз. 1) counts in the month of the accrual
/// document (`registered`). The exception is the pay for a period with kept earnings (vacation,
/// sick leave, pay by the average; `Method::kept_earnings`), which абз. 3 assigns to the months it
/// is accrued for, that is, its month of action (July vacation pay does not count toward June's
/// benefit). A September salary raise made by an October order, or a September bonus accrued in
/// October, is October income.
pub(crate) fn psp_month(kind: &AccrualKind, action: Period, registered: Period) -> Period {
    if kind.method.kept_earnings() {
        action
    } else {
        registered
    }
}

/// The source of a field in row `i` of the table `taxes`.
fn tax_field(i: usize, field: &str) -> Source {
    Source::field(format!("{T_TAXES}/{i}/{field}"))
}
/// Computes the taxes of the document's rows: PSP, PDFO and military levy on the month's income
/// (with the month's separate accrual documents, minus what they withheld), ESV by months of action
/// net of what other documents already charged, aggregated by person; and deductions.
///
/// Every number is a value of the trace builder (`module_sdk_ledger::kernel::trace::Calc`). While
/// the recalculation of
/// `doc.save` records (`ctx.explain()`), the rows get the traces of their PDFO base, PSP, PDFO,
/// military levy, net and ESV ([`put_traces`]); otherwise nothing is built.
pub fn compute_taxes(env: &Env<'_>, doc: &Document, p: Period) -> Result<TaxResult> {
    let month = TaxMonth::read(env, doc, p)?;
    let records = month.records()?;

    let mut taxes: HashMap<Id, EmployeeTaxes> = HashMap::new();
    // The ESV lines with the number of the employee's row in the table `taxes`.
    let mut esv: Vec<(usize, EsvLine)> = Vec::new();
    let mut contributions = Contributions::new(&month);
    for person in records::persons(&records) {
        let info = PersonInfo::of(env.ctx, &person.records[0].emp)?;
        let benefits = psp::of_person(&month, &person.records, &info);
        for (record, psp) in person.records.iter().zip(benefits) {
            taxes.insert(record.emp.id, withheld::record_taxes(&month, record, psp));
        }
        for line in contributions.of_person(&person, &info)? {
            let t = taxes_of(&mut taxes, line.employee)?;
            t.esv += line.esv;
            esv.push((t.row, line));
        }
    }

    // The deductions are taken after the taxes.
    let deductions = deductions::compute(&PayrollMonth {
        env,
        doc,
        p,
        rows: &month.rows,
        interim: &month.interim,
        taxes: &taxes,
        rates: &month.rates,
    })?;
    for line in &deductions {
        let t = taxes_of(&mut taxes, line.employee)?;
        t.deductions += line.withheld;
        t.to_pay -= line.withheld;
    }
    let storno = storno_debts(env, doc, p, &month.rows, &mut taxes)?;

    let mut employees: Vec<EmployeeTaxes> = taxes.into_values().collect();
    employees.sort_by_key(|t| t.row);
    if month.ex.is_on() {
        for t in &mut employees {
            t.traces.to_pay = net_pay_trace(month.ex, t.row, t);
        }
    }
    esv.sort_by_key(|(row, line)| (*row, line.action));
    Ok(TaxResult {
        employees,
        esv: esv.into_iter().map(|(_, line)| line).collect(),
        deductions,
        storno,
    })
}

/// The taxes of an employee of the computation.
fn taxes_of(taxes: &mut HashMap<Id, EmployeeTaxes>, employee: Id) -> Result<&mut EmployeeTaxes> {
    taxes.get_mut(&employee).ok_or_else(|| {
        Error::internal(format!(
            "податки місяця: працівника {employee} немає серед рядків документа"
        ))
    })
}

/// The document's vacation pay storno debts ([`StornoDebt`]); the part above the limit is added
/// back to the wages to pay. The debt is the difference between the wages to pay with and without
/// the storno rows, both before the deductions. The month's taxes are computed both ways, so the
/// rounding is that of the month.
fn storno_debts(
    env: &Env<'_>,
    doc: &Document,
    p: Period,
    rows: &[AccrualRow],
    taxes: &mut HashMap<Id, EmployeeTaxes>,
) -> Result<Vec<StornoDebt>> {
    if !rows.iter().any(is_storno) {
        return Ok(Vec::new());
    }
    let mut plain = doc.clone();
    let mut kept = Vec::new();
    for r in doc.rows(T_ACCRUALS) {
        if AccrualRow::from_row(r, p)?.is_none_or(|a| !is_storno(&a)) {
            kept.push(r.clone());
        }
    }
    *plain.rows_mut(T_ACCRUALS) = kept;
    let without = compute_taxes(env, &plain, p)?;
    let limits = deduction_limits(env.ctx, p.last_day())?;
    let mut out = Vec::new();
    for w in &without.employees {
        let Some(t) = taxes.get_mut(&w.employee) else {
            continue;
        };
        let storno: Amount = rows
            .iter()
            .filter(|r| r.employee == w.employee && is_storno(r))
            .map(|r| -r.amount)
            .sum();
        if !storno.is_positive() {
            continue;
        }
        let net = w.to_pay + w.deductions;
        let debt = (net - (t.to_pay + t.deductions)).max_of(Amount::ZERO);
        // ч. 1 ст. 128 КЗпП: «загальний розмір усіх відрахувань … не може перевищувати двадцяти
        // процентів … заробітної плати, яка належить до виплати» (`payroll.deduction_limit_general`)
        let limit = (Amount::new(net.decimal() * limits.general.value()) - t.deductions)
            .max_of(Amount::ZERO);
        let withheld = debt.min_of(limit);
        let unwithheld = debt - withheld;
        t.storno_unwithheld = unwithheld;
        t.to_pay += unwithheld;
        out.push(StornoDebt {
            employee: w.employee,
            storno,
            debt,
            net,
            limit,
            withheld,
            unwithheld,
        });
    }
    Ok(out)
}

/// Sets the tax-free part of the rows of kinds with a limit ([`ExemptRule`]); the excess is taxed.
/// The limits follow the parameters in force on 1 January of the year of the accrual:
///
/// * нецільова матеріальна допомога (ПКУ пп. 170.7.3): per person, the total for the calendar year
///   within the income limit of пп. 169.4.1 (`payroll.psp_income_limit`: 1,4 × the subsistence
///   minimum, rounded to 10 UAH; 2026 — 4 660,00);
/// * подарунки (пп. 165.1.39): per person, the total for the month within 25 % of the minimum wage
///   (2026 — 8 647,00 × 25 % = 2 161,75);
/// * допомога на поховання (пп. 165.1.22 «б»): every row within twice the limit of пп. 169.4.1
///   (2026 — 9 320,00), because the limit is for one deceased;
/// * медичне страхування (пп. 164.2.16 «в»): per person, within a share of the wage of the month
///   ([`premiums::apply_limit`]).
///
/// The rows of earlier documents of the year or the month use a shared limit first.
pub fn apply_exempt_limits(env: &Env<'_>, doc: &mut Document, p: Period) -> Result<()> {
    let bound = history_bound(doc);
    let doc_id = doc.id;
    let mut remaining: HashMap<(String, ExemptRule), Amount> = HashMap::new();
    for r in doc.rows_mut(T_ACCRUALS).iter_mut() {
        r.unset(AccrualLine::F.exempt);
    }
    premiums::apply_limit(env, doc, p)?;

    let rows = doc.rows_mut(T_ACCRUALS);
    for r in rows.iter_mut() {
        let Some(a) = AccrualRow::from_row(r, p)? else {
            continue;
        };
        let Some(rule) = env.kinds.get(&a.kind).and_then(|k| k.exempt) else {
            continue;
        };
        if !a.amount.is_positive() || rule == ExemptRule::Insurance {
            continue;
        }
        let exempt = if rule == ExemptRule::BurialAid {
            a.amount.min_of(exempt_limit(env, rule, p)?)
        } else {
            let emp = Employee::load(env.ctx, &a.employee)?;
            let left = match remaining.entry((emp.person_key(), rule)) {
                Entry::Occupied(left) => left.into_mut(),
                Entry::Vacant(slot) => {
                    let used = used_of_limit(env, &emp, rule, p, (bound, doc_id))?;
                    slot.insert((exempt_limit(env, rule, p)? - used).max_of(Amount::ZERO))
                }
            };
            let exempt = a.amount.min_of(*left);
            *left -= exempt;
            exempt
        };
        if exempt.is_positive() {
            r.put("exempt", exempt);
        }
    }
    Ok(())
}

/// The burial aid of the employer not taxed for one deceased, by the norms of 1 January of the year
/// of `on` (пп. 165.1.22 «б», абз. 1 пп. 169.4.1 ПКУ).
pub(crate) fn burial_aid_limit(ctx: &dyn BoundedReads, on: Date) -> Result<Amount> {
    let on = Period::of(on).year_start().first_day();
    let mult = payroll_norms::BURIAL_AID_EXEMPT_MULT.on(ctx, on)?;
    Ok(Rates::on(ctx, on)?
        .psp_limit
        .mul_dec(mult.exact().decimal()))
}

/// The tax-free limit of `rule` for an accrual of month `p`.
fn exempt_limit(env: &Env<'_>, rule: ExemptRule, p: Period) -> Result<Amount> {
    let on = p.year_start().first_day();
    match rule {
        ExemptRule::AnnualAid => Ok(Rates::on(env.ctx, on)?.psp_limit),
        ExemptRule::BurialAid => burial_aid_limit(env.ctx, on),
        ExemptRule::MonthlyGifts => {
            let share = payroll_norms::GIFT_EXEMPT_SHARE
                .on(env.ctx, on)?
                .ok_or_else(|| Error::business(payroll_norms::GIFTS_BEFORE_2019))?;
            Ok(rates::min_wage(env.ctx, on)?.part(share, Rounding::Kopeck))
        }
        ExemptRule::Insurance => Err(Error::internal(
            "межу страхового платежу рахують від зарплати, а не від розміру на 1 січня",
        )),
    }
}

/// What other documents granted earlier under the shared limit of `rule` to any record of the
/// person: in the year of `p` for the aid, in the month `p` for the gifts. Reads each record's
/// movements from the first day of that period, not the employee's whole history.
fn used_of_limit(
    env: &Env<'_>,
    emp: &Employee,
    rule: ExemptRule,
    p: Period,
    (bound, doc): (MomentBound, Id),
) -> Result<Amount> {
    let (from, to) = match rule {
        ExemptRule::AnnualAid => (p.year_start().first_day(), p.year_end().last_day()),
        ExemptRule::MonthlyGifts | ExemptRule::BurialAid | ExemptRule::Insurance => {
            (p.first_day(), p.last_day())
        }
    };
    let mut records = vec![emp.clone()];
    records.extend(env.same_person(emp).into_iter().cloned());
    let mut used = Amount::ZERO;
    for e in &records {
        used += employee_facts_from(
            env.ctx,
            &env.org,
            e.reference(),
            from,
            bound,
            Some(AnyDocRef(doc)),
        )?
        .iter()
        .filter(|f| (from..=to).contains(&f.moment.date))
        .filter(|f| env.kinds.get(&f.kind).and_then(|k| k.exempt) == Some(rule))
        .map(|f| f.amount)
        .sum::<Amount>();
    }
    Ok(used)
}

/// An employee's PDFO rates `(general, preferential)` when the Дія Сіті rate applies in the month
/// of `rates` ([`settlement_split`] weighs the PDFO of the accounts by them).
pub fn diia_split_rates(rates: &Rates, emp: &Employee) -> Option<(Percent, Percent)> {
    rates
        .diia_pdfo_rate
        .filter(|_| crate::payroll::queries::diia::is_specialist(emp))
        .map(|d| (rates.pdfo_rate, d))
}

/// The rates for the parts of a person's taxes by income feature ([`tax_parts`]): the PDFO rate (18
/// %), the preferential rate of a specialist of a Дія Сіті resident in the month (5 %), the
/// military levy rate and whether the natural coefficient applies to the levy base.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PartRates {
    pub pdfo: Percent,
    pub preferential: Option<Percent>,
    pub military_levy: Percent,
    pub military_levy_natural: bool,
}

impl PartRates {
    /// The rates of `emp` in the month of `rates` ([`Rates::of_month`]).
    pub fn of(rates: &Rates, emp: &Employee) -> Self {
        PartRates {
            pdfo: rates.pdfo_rate,
            preferential: rates.diia_percent_for(emp),
            military_levy: rates.military_levy_rate,
            military_levy_natural: rates.military_levy_natural,
        }
    }

    /// The rates for a person whose card is not an employee card (a contractor on an act): no
    /// preferential rate, because an act with a single feature gets its whole tax anyway.
    pub fn general(rates: &Rates) -> Self {
        PartRates {
            pdfo: rates.pdfo_rate,
            preferential: None,
            military_levy: rates.military_levy_rate,
            military_levy_natural: rates.military_levy_natural,
        }
    }
}

/// The single term of an accrual row: its feature, its PDFO base and its military levy base. The
/// PDFO base is `accrued − exempt`, grossed up by the natural coefficient `100 / (100 − rate)`
/// where the kind says so (п. 164.5 ПКУ: income in kind, the per diem above the norm), at the rate
/// of the row (5 % for the preferential wages of a Дія Сіті specialist, пп. 170.14¹.2; else 18 %).
/// The military levy base takes the coefficient only when the norm `payroll.military_levy_natural`
/// says so. A base that the kind does not tax is zero. The bases of the document
/// ([`IncomeSums::add_term`]), the parts ([`tax_parts`]) and the shares of the rows in 1-ПВ use
/// this term.
pub fn row_term(k: &AccrualKind, r: &AccrualRow, rates: &PartRates) -> rules::FeatureTerm {
    let taxable = r.amount - r.exempt;
    let grossed = if k.natural {
        rules::natural_base(taxable, rates.pdfo.fraction())
    } else {
        taxable
    };
    let pdfo_rate = match rates.preferential {
        Some(p) if k.diia_preferential => p,
        _ => rates.pdfo,
    };
    rules::FeatureTerm {
        feature: k.income_feature,
        pdfo_base: if k.pdfo { grossed } else { Amount::ZERO },
        pdfo_rate,
        ml_base: match (k.military_levy, rates.military_levy_natural) {
            (false, _) => Amount::ZERO,
            (true, true) => grossed,
            (true, false) => taxable,
        },
        ml_rate: rates.military_levy,
    }
}

/// Splits the PDFO `pdfo` and the military levy `military_levy` that a document withheld from
/// `employee`, whose rows in the document are `rows`, by income feature ([`rules::pdfo_by_code`]).
/// Each feature has its own base and rate, with the base grossed up by the natural coefficient
/// where the kind says so (п. 164.5 ПКУ): the preferential wages of a Дія Сіті specialist at 5 %
/// (пп. 170.14¹.2), the rest at 18 %; the wages take what is left. The posting of the register
/// `payroll.taxes` and 4ДФ (графи 4а, 5а, 4, 5) read the parts this way.
pub fn tax_parts(
    kinds: &Kinds,
    rates: &PartRates,
    rows: &[AccrualRow],
    employee: &Id,
    pdfo: Amount,
    military_levy: Amount,
) -> Result<rules::PdfoByFeature> {
    let mut terms: Vec<rules::FeatureTerm> = Vec::new();
    for r in rows.iter().filter(|r| &r.employee == employee) {
        let k = kinds.require(&r.kind)?;
        if k.pdfo || k.military_levy {
            terms.push(row_term(k, r, rates));
        }
    }
    Ok(rules::pdfo_by_code(&terms, pdfo, military_levy))
}

/// Splits an employee's withholdings between the settlement accounts (661/663):
/// `(account, payable gross, pdfo, military levy)`, 661 first. Tax-only income (additional benefit)
/// adds to the withholdings of its account but not to the payable gross. With the Дія Сіті rates
/// (`diia`: general and preferential PDFO rate) the PDFO is split by the tax of each account (wages
/// at 5 % on 661, sick pay at 18 % on 663), not by the bases. The social tax benefit is split
/// between the parts proportionally ([`rules::psp_on_general`]): it reduces every part by the same
/// share, so the tax of each account after the benefit is proportional to its tax before it and
/// these weights give the split of [`rules::pdfo_diia`] (to the kopeck of the rounding): wages
/// 3 000 + sick 1 000, ПСП 1 664, ПДФО 192,72 → weights 150,00 and 180,00 → 87,60 on 661 and 105,12
/// on 663.
pub fn settlement_split(
    kinds: &Kinds,
    rows: &[AccrualRow],
    employee: &Id,
    pdfo: Amount,
    military_levy: Amount,
    diia: Option<(Percent, Percent)>,
) -> Result<Vec<(String, Amount, Amount, Amount)>> {
    let mut accounts: BTreeMap<String, (Amount, Amount, Amount)> = BTreeMap::new();
    let mut preferential: BTreeMap<String, Amount> = BTreeMap::new();
    for r in rows.iter().filter(|r| &r.employee == employee) {
        let k = kinds.require(&r.kind)?;
        let e = accounts.entry(k.credit_account.clone()).or_insert((
            Amount::ZERO,
            Amount::ZERO,
            Amount::ZERO,
        ));
        if !k.tax_only {
            e.0 += r.amount;
        }
        if k.pdfo {
            e.1 += r.amount - r.exempt;
            if k.diia_preferential {
                *preferential
                    .entry(k.credit_account.clone())
                    .or_insert(Amount::ZERO) += r.amount - r.exempt;
            }
        }
        if k.military_levy {
            e.2 += r.amount - r.exempt;
        }
    }
    if accounts.is_empty() {
        // The employee has no rows in the document (only separate accruals in the month), so the
        // correction of the withholdings goes to 661.
        if pdfo.is_zero() && military_levy.is_zero() {
            return Ok(Vec::new());
        }
        return Ok(vec![(
            module_sdk_ledger::acc::WAGES.code().to_string(),
            Amount::ZERO,
            pdfo,
            military_levy,
        )]);
    }
    let list: Vec<(String, (Amount, Amount, Amount))> = accounts.into_iter().collect();
    let weights: Vec<Amount> = list
        .iter()
        .map(|(acc, v)| match diia {
            Some((rate, diia_rate)) => {
                // saturate: an account with no preferential (Дія Сіті) base has none, so its whole
                // base is at the general rate
                let pref = preferential.get(acc).copied().unwrap_or(Amount::ZERO);
                (v.1 - pref).mul_dec(rate.fraction()) + pref.mul_dec(diia_rate.fraction())
            }
            None => v.1,
        })
        .collect();
    let pdfo = rules::split_by_weights(pdfo, &weights);
    let ml = rules::split_by_weights(
        military_levy,
        &list.iter().map(|(_, v)| v.2).collect::<Vec<_>>(),
    );
    Ok(list
        .into_iter()
        .enumerate()
        .map(|(i, (acc, v))| (acc, v.0, pdfo[i], ml[i]))
        .collect())
}
