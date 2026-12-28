//! The first step of [`compute_taxes`](super::compute_taxes): the accruals of the month by
//! employee record ([`TaxMonth`], [`Record`]), and the persons the records belong to ([`Person`]).

use std::collections::BTreeSet;

use module_sdk_ledger::explain::Explain;
use module_sdk_ledger::kernel::trace::DocRef;
use module_sdk_ledger::kinds::Employee as EmployeeKind;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Ref};

use super::{IncomeSums, TermSource, accrual_row_index, employees_in_order, psp_month};
use crate::hr::Employee;
use crate::model::changed_rules::PSP_CHILDREN_SUM;
use crate::payroll::calc::esv::esv_prev;
use crate::payroll::calc::vacation_storno::is_storno;
use crate::payroll::calc::{AccrualRow, Env, accrual_rows};
use crate::payroll::documents::interim::{self, InterimDoc};
use crate::payroll::model::rates::{Rates, StaffRates};
use crate::payroll::registers::payroll_accruals::{employee_action_facts, history_bound};

/// What every step of the computation reads: the rows of the document, the separate accrual
/// documents of the month and the month's rates.
///
/// `Env::month_facts`, used by [`esv_prev`] and [`TaxMonth::psp_income`], reads the accruals dated
/// in a month once for all the employees and months of the computation.
pub(super) struct TaxMonth<'a> {
    pub env: &'a Env<'a>,
    pub ex: Explain<'a>,
    pub doc: AnyDocRef,
    pub p: Period,
    pub bound: MomentBound,
    pub rates: StaffRates<'a>,
    pub rows: Vec<AccrualRow>,
    /// The numbers of `rows` in the table `accruals`.
    row_index: Vec<usize>,
    pub interim: Vec<InterimDoc>,
    pub interim_ids: BTreeSet<Id>,
    /// Whether [`PSP_CHILDREN_SUM`] acts.
    pub sum_children: bool,
}

/// One employee record of the computation.
pub(super) struct Record {
    pub emp: Employee,
    /// The rates of the month for the employee.
    pub rates: Rates,
    /// Its row number in the table `taxes`.
    pub row: usize,
    /// The income accrued by the document, and by the separate documents of the month.
    pub own: IncomeSums,
    pub other: IncomeSums,
    pub other_pdfo: Amount,
    pub other_military_levy: Amount,
    pub psp_income: PspIncome,
    /// The document accrues nothing to the employee, but charges the addition to the ESV base of
    /// the month ([`TaxMonth::base_only_employees`]).
    pub base_only: bool,
    /// The document reverses the vacation pay of the days granted in advance
    /// ([`crate::payroll::calc::vacation_storno`]).
    pub vacation_storno: bool,
}

impl Record {
    /// The PDFO base of the whole month.
    pub fn pdfo_base(&self) -> Amount {
        self.of_month(self.own.pdfo_base + self.other.pdfo_base)
    }

    pub fn military_levy_base(&self) -> Amount {
        self.of_month(self.own.military_levy_base + self.other.military_levy_base)
    }

    /// A base of the month. The storno of the vacation pay decreases the income of the month of the
    /// dismissal to zero at most: the employer does not take back the taxes of the rest (ПКУ and
    /// Порядок № 4 know no negative income of a month in 4ДФ).
    fn of_month(&self, base: Amount) -> Amount {
        if self.exceeded_by_storno(base) {
            Amount::ZERO
        } else {
            base
        }
    }

    /// Whether the storno of the vacation pay is above the rest of the base.
    pub fn exceeded_by_storno(&self, base: Amount) -> bool {
        self.vacation_storno && base.is_negative()
    }
}

/// The month's wage income of a record for the PSP limit.
#[derive(Debug, Clone, Copy)]
pub(super) struct PspIncome {
    /// Accrued by the document in `own_rows` rows.
    pub own: Amount,
    pub own_rows: usize,
    pub others: Amount,
}

/// The records of one natural person in the document.
pub(super) struct Person<'r> {
    pub key: String,
    /// In the order of the document; at least one.
    pub records: Vec<&'r Record>,
}

/// The persons in the order of their first record.
pub(super) fn persons(records: &[Record]) -> Vec<Person<'_>> {
    let mut out: Vec<Person<'_>> = Vec::new();
    for record in records {
        let key = record.emp.person_key();
        match out.iter_mut().find(|p| p.key == key) {
            Some(person) => person.records.push(record),
            None => out.push(Person {
                key,
                records: vec![record],
            }),
        }
    }
    out
}

impl<'a> TaxMonth<'a> {
    pub fn read(env: &'a Env<'a>, doc: &Document, p: Period) -> Result<Self> {
        let rows = accrual_rows(doc, p)?;
        let row_index = accrual_row_index(doc, p)?;
        // A separate document that recalculates the month itself may be posted already.
        let interim: Vec<InterimDoc> = interim::load_month(env.ctx, &env.org, p)?
            .into_iter()
            .filter(|d| d.id != doc.id)
            .collect();
        Ok(TaxMonth {
            env,
            ex: env.ctx.explain(),
            doc: AnyDocRef(doc.id),
            p,
            bound: history_bound(doc),
            rates: StaffRates::of_month(env.ctx, &env.org, p)?,
            rows,
            row_index,
            interim_ids: interim.iter().map(|d| d.id).collect(),
            interim,
            sum_children: env.acts(&PSP_CHILDREN_SUM, p)?,
        })
    }

    /// The records of the table `taxes` in its order: the employees of the document's rows, those
    /// of the separate documents of the month, then those with only an ESV base.
    pub fn records(&self) -> Result<Vec<Record>> {
        let mut employees = employees_in_order(&self.rows);
        for r in self.interim.iter().flat_map(|d| &d.rows) {
            if !employees.contains(&r.employee) {
                employees.push(r.employee);
            }
        }
        let with_income = employees.len();
        employees.extend(self.base_only_employees(&employees)?);
        employees
            .iter()
            .enumerate()
            .map(|(row, id)| self.record(row, id, row >= with_income))
            .collect()
    }

    /// The social tax benefit the last payments of the month to the dismissed `employee` applied.
    pub fn taken_psp(&self, employee: &Id) -> Amount {
        self.interim
            .iter()
            .flat_map(|d| &d.taxes)
            .filter(|t| t.employee == *employee)
            .filter_map(|t| t.month.as_ref())
            .map(|m| m.psp)
            .sum()
    }

    pub fn record(&self, row: usize, id: &Id, base_only: bool) -> Result<Record> {
        let emp = Employee::load(self.env.ctx, id)?;
        let rates = self.rates.of(&emp)?.into_owned();
        let kinds = &self.env.kinds;
        let own = IncomeSums::of_indexed(kinds, &rates, &self.rows, &self.row_index, id)?;

        let mut other = IncomeSums::default();
        let (mut other_pdfo, mut other_military_levy) = (Amount::ZERO, Amount::ZERO);
        for d in &self.interim {
            for r in d.rows.iter().filter(|r| r.employee == *id) {
                let source = DocRef::new(d.id, d.doc_type.clone(), d.number.clone(), d.date);
                other.add_term(
                    kinds.require(&r.kind)?,
                    r,
                    &rates,
                    Some(TermSource::Doc(source)),
                );
            }
            for t in d.taxes.iter().filter(|t| t.employee == *id) {
                other_pdfo += t.pdfo;
                other_military_levy += t.military_levy;
            }
        }

        Ok(Record {
            psp_income: self.psp_income(emp.reference())?,
            emp,
            rates,
            row,
            own,
            other,
            other_pdfo,
            other_military_levy,
            base_only,
            vacation_storno: self.rows.iter().any(|r| r.employee == *id && is_storno(r)),
        })
    }

    /// Wage income of the month for the PSP limit (ПКУ пп. 169.4.1; [`psp_month`]): the rows of the
    /// document (registered in the month) and of the other documents (registered by the document
    /// date) that count in the month.
    fn psp_income(&self, employee: Ref<EmployeeKind>) -> Result<PspIncome> {
        let (env, p) = (self.env, self.p);
        let counts = |kind: &Id, action: Period, registered: Period| {
            env.kinds.get(kind).is_some_and(|k| {
                k.pdfo && k.psp_income && !k.tax_only && psp_month(k, action, registered) == p
            })
        };
        let own: Vec<Amount> = self
            .rows
            .iter()
            .filter(|r| r.employee == employee.id() && counts(&r.kind, r.action, p))
            .map(|r| r.amount)
            .collect();

        // Reads the facts that can count in `p` by their keys, not from the employee's history. The
        // kinds with kept earnings count by the month of action, so these are their facts with
        // month of action `p`; the others count by the month of their document, so these are their
        // facts dated in `p` (the two sets do not overlap).
        let kept = env.kinds.ids_where(|k| k.method.kept_earnings());
        let doc = Some(self.doc);
        let by_action =
            employee_action_facts(env.ctx, &env.org, employee, p, &kept, self.bound, doc)?;
        let dated = env.month_facts(p, self.bound, doc)?;
        let others: Amount = by_action
            .iter()
            .chain(
                dated
                    .iter()
                    .filter(|f| f.employee == employee.id() && !kept.contains(&f.kind)),
            )
            .filter(|f| counts(&f.kind, f.action, Period::of(f.moment.date)))
            .map(|f| f.amount)
            .sum();
        Ok(PspIncome {
            own_rows: own.len(),
            own: own.into_iter().sum(),
            others,
        })
    }

    /// Employees absent in the month for whom the document accrues nothing (they are not in
    /// `present`), but whose ESV base of the month was accrued earlier below the minimum wage: the
    /// maternity benefit of a later month of the leave, accrued in the month the leave started. The
    /// month stays full (the employment continues), and its ESV is charged on at least the minimum
    /// wage (ч. 5 ст. 8 Закону № 2464-VI; ЗІР 201.04 № 39798: «якщо після помісячного розподілу суми
    /// допомоги … така сума за повний місяць становить менше мінімального розміру заробітної плати,
    /// єдиний внесок розраховується як добуток розміру мінімальної заробітної плати … та ставки»).
    /// The month's payroll charges the addition.
    fn base_only_employees(&self, present: &[Id]) -> Result<Vec<Id>> {
        let (env, p) = (self.env, self.p);
        // Loads the month's absences of the employees without rows through the index of parties, in
        // one load for all of them. The list keeps the order of the organization's
        // [`crate::hr::Absences::load`] (documents in the order of the books, the travellers of a
        // trip in the order of its rows, then the suspensions by employee), so the rows of the table
        // `taxes` come in that order.
        let absent: Vec<Id> = env
            .employees()
            .map(|e| e.id)
            .filter(|id| !present.contains(id))
            .collect();
        let absences = env.absences_of(&absent)?;
        let mut out: Vec<Id> = Vec::new();
        for a in absences
            .list
            .iter()
            .filter(|a| a.from <= p.last_day() && p.first_day() <= a.to)
        {
            if out.contains(&a.employee) {
                continue;
            }
            let emp = Employee::load(env.ctx, &a.employee)?;
            if emp.org != Some(env.org) || !emp.is_main() || emp.employment.is_contractor() {
                continue;
            }
            let prev = esv_prev(
                env,
                emp.reference(),
                p,
                self.bound,
                Some(self.doc),
                &self.interim_ids,
            )?;
            if prev.base.is_positive() && prev.eff < self.rates.month().min_wage {
                out.push(emp.id);
            }
        }
        Ok(out)
    }
}
