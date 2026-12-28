//! The traces of the amounts of the deduction lines (the explanations of
//! `payroll.deduction_limits`) apart from the amount withheld ([`super::limits`]).

use module_sdk_ledger::explain::{Explain, Subject};
use module_sdk_ledger::kernel::trace::{Calc, Source, Trace, Val};
use module_sdk_ledger::prelude::*;

use super::DeductionLine;
use super::base::{Base, SourceRow, sum_t};
use super::due::{LineDue, claim_t, less_interim_t, registered};
use crate::payroll::calc::{T_DEDUCTIONS, T_TAXES};
use crate::payroll::documents::deduction_order::{EXECUTOR_DEBTS, ExecutorDebtLine};
use crate::payroll::domain::rules::taxes::non_negative_t;
use crate::payroll::explain::deductions as rule;

/// The trace of what a writ as a sum leaves due from a separate payment (the `due` field of its
/// row, rule `payroll.deduction_limits`): the claim of the month ([`claim_t`]) less what the
/// payments of the month before it withheld.
pub(super) fn rest_due_trace(ex: Explain<'_>, line: &LineDue<'_>, net: &Base) -> Option<Trace> {
    if !ex.is_on() {
        return None;
    }
    let mut c = Calc::on();
    let v = claim_t(&mut c, line, net);
    let v = if line.interim_withheld.is_zero() {
        v
    } else {
        less_interim_t(&mut c, line, &v)
    };
    c.finish(rule::DEDUCTION_LIMITS, &v)
}

/// The trace of the amount due of a debt in a share or a percentage of the income (the `due` field
/// of its row, rule `payroll.deduction_limits`): the share or percentage of the base, not more than
/// what is left of the debt ([`claim_t`]); `None` for the other lines and while recording is off.
pub(super) fn debt_due_trace(ex: Explain<'_>, line: &LineDue<'_>, net: &Base) -> Option<Trace> {
    if !ex.is_on() || line.income_due.is_none() || !line.is_debt() {
        return None;
    }
    let mut c = Calc::on();
    let v = claim_t(&mut c, line, net);
    debug_assert_eq!(v.amount(), line.due, "the amount due of the trace");
    c.finish(rule::DEDUCTION_LIMITS, &v)
}

/// The trace of the shortfall carried from earlier months to this one (the `carried` field of a
/// payroll row, rule `payroll.deduction_limits`): what was due under the order before less what was
/// withheld, from the deductions register (ст. 71 ч. 6 Закону № 1404-VIII: the alimony not withheld
/// becomes arrears). `None` if there is no shortfall or recording is off.
pub(super) fn carried_trace(ex: Explain<'_>, line: &LineDue<'_>) -> Option<Trace> {
    if !ex.is_on() || line.carried.is_zero() {
        return None;
    }
    let o = line.order;
    let mut c = Calc::on();
    // The current alimony: the months of the shortfall only (the overpayment of the others is not
    // set off), from the sum the executor calculated.
    let (due, withheld) = match &line.balance {
        Some((b, _)) => (b.due, b.withheld),
        None => (line.prev_due, line.prev_withheld),
    };
    let due = c.amount("dueBefore", due, registered(o));
    let due = match &line.balance {
        Some((b, Some(e))) if b.start.is_positive() => {
            let start = c.amount("executorDebt", b.start, || {
                o.source(&format!(
                    "{}/{}/{}",
                    EXECUTOR_DEBTS.name(),
                    e.row,
                    ExecutorDebtLine::F.debt_amount.name()
                ))
            });
            c.add(&start, &due)
        }
        _ => due,
    };
    let withheld = c.amount("withheldBefore", withheld, registered(o));
    let v = c.sub_nonzero(&due, &withheld);
    let v = non_negative_t(&mut c, &v);
    debug_assert_eq!(
        v.amount(),
        line.carried,
        "the shortfall carried of the trace"
    );
    c.finish(rule::DEDUCTION_LIMITS, &v)
}

/// The trace of what the separate payments of the month withheld under an order (the
/// column `interimWithheld` of the payroll): the amounts withheld of their rows of `deductions`.
pub(super) fn interim_withheld_trace(ex: Explain<'_>, parts: &[SourceRow]) -> Option<Trace> {
    if parts.is_empty() {
        return None;
    }
    let mut c = ex.calc();
    let vals: Vec<Val> = parts
        .iter()
        .map(|r| {
            c.amount("interimWithheld", r.amount, || {
                r.field(T_DEDUCTIONS, "withheld")
            })
        })
        .collect();
    let v = sum_t(&mut c, &vals);
    c.finish(rule::DEDUCTION_LIMITS, &v)
}

/// Puts the traces of the deduction lines at the addresses of their numbers: the fields `base`,
/// `due` and `withheld` of the rows of `deductions` (written in the same order). Does nothing while
/// recording is off.
pub fn put_traces(ex: Explain<'_>, lines: &[DeductionLine]) {
    if !ex.is_on() {
        return;
    }
    for (i, l) in lines.iter().enumerate() {
        for (field, trace) in &l.traces {
            ex.put(
                || Subject::cell(T_DEDUCTIONS, i, field),
                Some(trace.clone()),
            );
        }
    }
}

/// Puts the traces of the `deductions` column of the withholdings of a separate payment (the sum of
/// the amounts withheld in the employee's `deductions` rows) at the cells of `taxes` (the rows of
/// `taxes` in the order of `employees`).
pub fn put_interim_total_traces(ex: Explain<'_>, employees: &[Id], lines: &[DeductionLine]) {
    if !ex.is_on() {
        return;
    }
    for (k, emp) in employees.iter().enumerate() {
        let mut c = ex.calc();
        let vals: Vec<Val> = lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.employee == *emp)
            .map(|(j, l)| {
                c.amount("withheld", l.withheld, || {
                    Source::field(format!("{T_DEDUCTIONS}/{j}/withheld"))
                })
            })
            .collect();
        if vals.is_empty() {
            continue;
        }
        let v = sum_t(&mut c, &vals);
        ex.put(
            || Subject::cell(T_TAXES, k, "deductions"),
            c.finish(rule::DEDUCTION_LIMITS, &v),
        );
    }
}
