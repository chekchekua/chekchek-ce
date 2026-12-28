//! The premiums of the voluntary medical insurance the employer paid for the employees in a month
//! (`payroll.staff_insurance`): the rows of the payroll ([`month_rows_t`]) and their tax-free part
//! ([`apply_limit`]). A contractor's premium is taxed by his act
//! ([`crate::payroll::documents::gph_act`]).
//!
//! The limit is a share of the wage accrued for the month the premium is paid in (ПКУ пп. 164.2.16
//! «в»): the rows of this document and the accruals of the other documents of all the labour
//! records of the person here. A premium whose document came after the payroll of its month is
//! taxed by the next payroll within the limit of its own month ([`super::late::Late::rows`]).

use module_sdk_ledger::explain::Subject;
use module_sdk_ledger::kernel::trace::Source;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::AnyDocRef;
use module_sdk_ledger::typed::TypedRow as _;

use crate::hr::Employee;
use crate::payroll::calc::salary::{RowTraces, calc_of};
use crate::payroll::calc::{AccrualRow, Env, T_ACCRUALS};
use crate::payroll::documents::payroll_accrual::model::AccrualLine;
use crate::payroll::documents::staff_insurance::premium::{self, IncomePart, LimitBase};
use crate::payroll::explain::premiums::INSURANCE_PREMIUM;
use crate::payroll::model::catalogs::accrual_kind::standard::STANDARD_KINDS;
use crate::payroll::model::catalogs::accrual_kind::{AccrualKind, ExemptRule, Method, kind_codes};
use crate::payroll::registers::payroll_accruals::{ACCRUALS, employee_action_facts, history_bound};

/// The premiums of the employees paid in month `p`, with the traces of the amounts when `on`.
pub(crate) fn month_rows_t(
    env: &Env<'_>,
    p: Period,
    on: bool,
) -> Result<Vec<(AccrualRow, RowTraces)>> {
    let paid = premium::paid(env.ctx, &env.org, (p.first_day(), p.last_day()))?;
    let mut out = Vec::with_capacity(paid.len());
    for one in paid {
        let person = Employee::load(env.ctx, &one.employee.id())?;
        if person.employment.is_contractor() {
            continue;
        }
        let kind = env.kinds.by_code(kind_codes::INSURANCE)?;
        let traces = one.trace(calc_of(on)).map(|t| ("amount", t));
        out.push((one.accrual(kind), traces.into_iter().collect()));
    }
    Ok(out)
}

/// Whether an accrual of the kind is the wage the limit is counted from: a payment of the wage fund
/// (Інструкція № 5, розд. 2) under a labour contract.
fn is_wage(kind: &AccrualKind) -> bool {
    kind.wage_fund.in_fund() && !kind.tax_only && kind.method != Method::Gph
}

fn is_premium(kind: &AccrualKind) -> bool {
    kind.exempt == Some(ExemptRule::Insurance)
}

/// Sets the tax-free part of the premiums among the rows of `doc`.
pub(super) fn apply_limit(env: &Env<'_>, doc: &mut Document, p: Period) -> Result<()> {
    let mut rows = Vec::new();
    for (i, row) in doc.rows(T_ACCRUALS).iter().enumerate() {
        if let Some(row) = AccrualRow::from_row(row, p)? {
            rows.push((i, row));
        }
    }
    let of = |row: &AccrualRow, test: fn(&AccrualKind) -> bool| {
        env.kinds.get(&row.kind).is_some_and(test)
    };

    let ex = env.ctx.explain();
    for (k, (i, row)) in rows.iter().enumerate() {
        if !of(row, is_premium) || !row.amount.is_positive() {
            continue;
        }
        let person = Person::of(env, row)?;
        let of_month =
            |other: &AccrualRow| person.has(&other.employee) && other.action == row.action;
        let wage = rows.iter().map(|(_, r)| r).filter(|r| of(r, is_wage));
        let earlier = rows[..k]
            .iter()
            .map(|(_, r)| r)
            .filter(|r| of(r, is_premium));
        let mut income = person.accrued(env, doc, row.action, is_wage)?;
        income.extend(wage.filter(|r| of_month(r)).map(|r| (r.kind, r.amount)));
        let mut used = person.accrued(env, doc, row.action, is_premium)?;
        used.extend(earlier.filter(|r| of_month(r)).map(|r| (r.kind, r.amount)));
        let base = LimitBase {
            income: by_kind(env, &income)?,
            used: used.iter().map(|(_, amount)| *amount).sum(),
        };

        let mut c = ex.calc();
        let premium = c.amount("premium", row.amount, || {
            Source::field(format!("{T_ACCRUALS}/{i}/amount"))
        });
        let employee = row.employee;
        let register = || {
            Source::register(ACCRUALS)
                .filter("employee", employee)
                .filter("actionPeriod", row.action)
        };
        let exempt = premium::exempt_t(&mut c, env.ctx, row.action, &base, (&premium, register))?;

        if exempt.amount().is_positive() {
            doc.rows_mut(T_ACCRUALS)[*i].write(AccrualLine::F.exempt, exempt.amount());
        }
        ex.put(
            || Subject::cell(T_ACCRUALS, *i, "exempt"),
            c.finish(INSURANCE_PREMIUM, &exempt),
        );
    }
    Ok(())
}

/// The accruals added up by their kinds, in the order the kinds first appear.
fn by_kind(env: &Env<'_>, accruals: &[(Id, Amount)]) -> Result<Vec<IncomePart>> {
    let mut sums: Vec<(Id, Amount)> = Vec::new();
    for (kind, amount) in accruals {
        match sums.iter_mut().find(|(known, _)| known == kind) {
            Some((_, sum)) => *sum += *amount,
            None => sums.push((*kind, *amount)),
        }
    }
    sums.into_iter()
        .map(|(kind, amount)| {
            Ok(IncomePart {
                code: explained_kind(env.kinds.require(&kind)?),
                amount,
            })
        })
        .collect()
}

/// How the table of the explanation names `kind`: by the code of a standard kind, which its rule
/// knows, or by the name the user gave to a kind of his own.
fn explained_kind(kind: &AccrualKind) -> String {
    if STANDARD_KINDS.iter().any(|k| k.code == kind.code) {
        kind.code.clone()
    } else {
        kind.name.clone()
    }
}

/// The records of a natural person in the organization.
struct Person(Vec<Employee>);

impl Person {
    fn of(env: &Env<'_>, row: &AccrualRow) -> Result<Self> {
        let record = Employee::load(env.ctx, &row.employee)?;
        let others: Vec<Employee> = env.same_person(&record).into_iter().cloned().collect();
        Ok(Person(std::iter::once(record).chain(others).collect()))
    }

    fn has(&self, employee: &Id) -> bool {
        self.0.iter().any(|e| e.id == *employee)
    }

    /// What the other documents accrued to the person for `month` of the kinds of `test`, by the
    /// kind.
    fn accrued(
        &self,
        env: &Env<'_>,
        doc: &Document,
        month: Period,
        test: fn(&AccrualKind) -> bool,
    ) -> Result<Vec<(Id, Amount)>> {
        let kinds = env.kinds.ids_where(test);
        let mut out = Vec::new();
        for record in &self.0 {
            let facts = employee_action_facts(
                env.ctx,
                &env.org,
                record.reference(),
                month,
                &kinds,
                history_bound(doc),
                Some(AnyDocRef(doc.id)),
            )?;
            out.extend(facts.iter().map(|f| (f.kind, f.amount)));
        }
        Ok(out)
    }
}
