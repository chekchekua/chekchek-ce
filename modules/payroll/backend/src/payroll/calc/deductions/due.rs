//! What an order takes from a payment before the limits: the amount due by the method of the order
//! ([`Due`]) and the claim of the line with what is left from the earlier months ([`LineDue`]).

use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::kernel::trace::{Calc, Reason, Source, Trace, Val};
use module_sdk_ledger::prelude::*;
use rust_decimal_macros::dec;

use super::alimony::share_of;
use super::base::Base;
use super::from_date::FromBases;
use super::orders::ExecutorDebt;
use super::{DeductionOrder, from_date, part_month};
use crate::payroll::documents::deduction_order::{DeductionKind, DeductionMethod};
use crate::payroll::domain::rules;
use crate::payroll::domain::rules::deductions::deduction_reasons as r;
use crate::payroll::domain::rules::taxes::{non_negative_t, zero_t};
use crate::payroll::explain::deductions as rule;
use crate::payroll::registers::payroll_deductions::DEDUCTIONS_REGISTER;

/// The amount due of an order by its method, with the base it is taken from.
pub(super) struct Due {
    pub base: Base,
    pub amount: Amount,
    /// The trace of the amount (`payroll.alimony`, `payroll.union_dues`).
    pub trace: Option<Trace>,
    /// The amount due shown inline in the trace of the withheld amount when it has no trace of its
    /// own: an order in percent of the net.
    pub percent: Option<Percent>,
    pub note: String,
}

impl Due {
    /// A sum of the order itself; the row shows the net as its base.
    pub fn sum(net: &Base, amount: Amount) -> Self {
        Due {
            base: net.clone(),
            amount,
            trace: None,
            percent: None,
            note: String::new(),
        }
    }

    /// A fixed sum of alimony (ст. 184 СК) of `month`: the sum of the order, by the calendar days in
    /// force in a month the order covers only part of.
    pub fn fixed_alimony(
        ex: module_sdk_ledger::explain::Explain<'_>,
        o: &DeductionOrder,
        net: &Base,
        month: Period,
    ) -> Self {
        let mut c = ex.calc();
        let v = c.amount("amount", o.amount, || o.source("amount"));
        let v = c.because(v, r::ALIMONY_FIXED_SUM);
        let v = part_month::part_t(&mut c, v, o, month);
        Due {
            trace: c.finish(rule::ALIMONY, &v),
            ..Due::sum(net, v.amount())
        }
    }

    /// A share of the alimony base (ч. 1 ст. 183 СК: the court sets the share, as the «Частка»
    /// field or the percent of the order as a share). `minimum` gives the guaranteed minimum of the
    /// children the amount is raised to, if it applies.
    pub fn share(
        ex: module_sdk_ledger::explain::Explain<'_>,
        o: &DeductionOrder,
        alimony: &Base,
        minimum: impl FnOnce(&mut Calc) -> Result<Option<Val>>,
    ) -> Result<Self> {
        let share = share_of(o)?;
        let mut c = ex.calc();
        let base = alimony.child(&mut c, "base");
        let minimum = minimum(&mut c)?;
        let (due, raised) = share.alimony_t(&mut c, o, &base, minimum.as_ref())?;

        let mut note = rule::alimony_share_note(&share.text(), alimony.amount);
        if raised {
            note = rule::alimony_minimum_note(&note, due.amount());
        }
        Ok(Due {
            base: alimony.clone(),
            amount: due.amount(),
            trace: c.finish(
                if o.kind.is_alimony() {
                    rule::ALIMONY
                } else {
                    rule::DEDUCTION_LIMITS
                },
                &due,
            ),
            percent: None,
            note,
        })
    }

    /// The percent `pct` of the net of the payment, or of the earnings from the date «Утримувати з»
    /// (`from`), which get a trace of their own.
    pub fn percent(
        ex: module_sdk_ledger::explain::Explain<'_>,
        o: &DeductionOrder,
        pct: Percent,
        net: &Base,
        from: Option<&FromBases>,
    ) -> Self {
        match from {
            Some(from) => {
                let (amount, trace) = from_date::percent_due_t(ex, o, pct, &from.net);
                Due {
                    trace,
                    ..Due::sum(&from.net, amount)
                }
            }
            None => Due {
                percent: Some(pct),
                ..Due::sum(
                    net,
                    Amount::new(net.amount.decimal() * pct.value() / dec!(100)),
                )
            },
        }
    }
}

/// A deduction line before the limits: the base, the amount due and their traces, and the claim.
pub(super) struct LineDue<'a> {
    pub order: &'a DeductionOrder,
    pub base: Base,
    pub due: Amount,
    /// The trace of the amount due, with its own subject.
    pub due_trace: Option<Trace>,
    pub due_percent: Option<Percent>,
    /// A debt as a share or a percentage of the income (alimony arrears, [`debt_of_income`]): that
    /// share or percentage of the base (the claim is not more than what is left of the debt) and
    /// the trace of a share (`payroll.alimony`).
    pub income_due: Option<(Amount, Option<Trace>)>,
    /// The month's amount the order asks for: the amount due with the shortfall carried from the
    /// earlier months, or the part of a debt.
    pub claim: Amount,
    pub carried: Amount,
    pub remaining_before: Amount,
    /// What was due under the order before (the payroll's history of earlier months): the operand
    /// of the trace of the carried shortfall ([`super::traces::carried_trace`]).
    pub prev_due: Amount,
    pub prev_withheld: Amount,
    /// The balance of the current alimony before the month and the calculation of the executor it
    /// goes on from ([`super::orders::alimony_balance`]); `None`: another deduction, a separate
    /// payment.
    pub balance: Option<(rules::AlimonyBalance, Option<&'a ExecutorDebt>)>,
    /// What the separate payments of the month withheld under the order.
    pub interim_withheld: Amount,
    pub note: String,
    /// The order of a damage waits for its execution (ч. 2 ст. 136 КЗпП).
    pub waits: bool,
}

impl<'a> LineDue<'a> {
    /// A line that claims the amount due and nothing of the earlier months.
    pub fn new(order: &'a DeductionOrder, due: Due) -> Self {
        LineDue {
            order,
            base: due.base,
            due: due.amount,
            due_trace: due.trace,
            due_percent: due.percent,
            income_due: None,
            claim: due.amount,
            carried: Amount::ZERO,
            remaining_before: Amount::ZERO,
            prev_due: Amount::ZERO,
            prev_withheld: Amount::ZERO,
            balance: None,
            interim_withheld: Amount::ZERO,
            note: due.note,
            waits: false,
        }
    }

    /// Whether the order is a debt until its total is withheld.
    pub fn is_debt(&self) -> bool {
        self.order.kind.is_debt(self.order.method)
    }

    /// The month's amount less what the separate payments of the month withheld.
    pub fn rest_of_month(&self) -> Amount {
        (self.claim - self.interim_withheld).max_of(Amount::ZERO)
    }
}

/// Adds a text to the note of a line.
pub(super) fn add_note(note: &mut String, text: &str) {
    if !note.is_empty() {
        note.push_str("; ");
    }
    note.push_str(text);
}

/// A debt whose monthly part is a share or a percentage of the income (alimony arrears «у розмірі …
/// відсотків» set by the resolution of the executor, Інструкція № 512/5 розд. X п. 3): the claim is
/// that share or percentage of the base, not more than what is left of the debt.
pub(super) fn debt_of_income(o: &DeductionOrder) -> bool {
    matches!(o.method, DeductionMethod::Share | DeductionMethod::Percent)
}

/// The monthly part of a debt with `left` of it: the fixed monthly sum, not more than what is left,
/// or all that is left.
pub(super) fn part_of_debt(o: &DeductionOrder, left: Amount) -> Amount {
    if has_monthly_part(o) {
        o.amount.min_of(left)
    } else {
        left
    }
}

fn has_monthly_part(o: &DeductionOrder) -> bool {
    o.amount.is_positive() && o.method != DeductionMethod::Total
}

/// Whether a writ as a sum is also withheld at each payment of wages: alimony as a fixed sum
/// (ст. 184 СК), a writ or a writ on a damage to health as a fixed monthly sum, and the alimony
/// arrears and the debts of the writs as a fixed monthly part or as the whole debt
/// ([`rules::PAYMENT_DEDUCTIONS`]). A payment withholds what is still due for the month after the
/// payments before it, within its own limits; the law does not say how a sum is split between the
/// payments of a month **(unverified)**. The orders of the employer, the trade union dues, the
/// loans and the voluntary deductions are withheld once a month, in the payroll.
pub fn per_payment_sum(o: &DeductionOrder) -> bool {
    let writ = matches!(
        o.kind,
        DeductionKind::AlimonyFixed
            | DeductionKind::AlimonyDebt
            | DeductionKind::Writ
            | DeductionKind::Damage
    );
    rules::PAYMENT_DEDUCTIONS.sums_each_payment() && writ && !per_payment(o)
}

/// Whether an order is withheld at each payment of the income it is due from: a writ whose amount
/// is a share or a percentage of that income (alimony as a share, ст. 183 СК; the other writs and
/// the writs on a damage to health in a share or a percentage; alimony arrears in a share or a
/// percentage of the income, not more than what is left of the debt). The deduction is made at each
/// payment and transferred within the term of that payment (ст. 69 ч. 1 Закону № 1404-VIII). A
/// fixed sum, and arrears as a fixed monthly sum or as the whole debt, do not depend on a separate
/// payment: they are withheld at each payment as the rest of the month ([`per_payment_sum`]). The
/// debts by the orders of the employer are withheld once a month.
pub fn per_payment(o: &DeductionOrder) -> bool {
    let of_income = matches!(o.method, DeductionMethod::Share | DeductionMethod::Percent);
    match o.kind {
        DeductionKind::AlimonyShare => true,
        DeductionKind::Writ | DeductionKind::Damage => of_income,
        // The arrears of alimony as a share or a percent of the income until the debt is paid
        // (Інструкція № 512/5 розд. X п. 3: the resolution of the executor sets «розмір
        // відрахувань»). Their size depends on the income of each payment, as for alimony as a
        // share (the percent is withheld from the vacation pay too). A fixed monthly sum or the
        // whole debt is the case of [`per_payment_sum`].
        DeductionKind::AlimonyDebt => of_income,
        DeductionKind::AlimonyFixed
        | DeductionKind::Art127
        | DeductionKind::OverpaidWages
        | DeductionKind::Damage136
        | DeductionKind::UnionDues
        | DeductionKind::Loan
        | DeductionKind::Voluntary => false,
    }
}

/// The claim of a line before the limits (rule `payroll.deduction_limits`): the amount due plus the
/// shortfall carried from earlier months, or the monthly part of a debt (a fixed sum, or a share or
/// percentage of the base `net`), not more than what is left of it; nothing for a damage order that
/// waits for its execution. Gives the operands of the trace of the withheld amount, and the trace
/// of the amount due of a debt in a share or a percentage of the income
/// ([`super::traces::debt_due_trace`]).
pub(super) fn claim_t(c: &mut Calc, line: &LineDue<'_>, net: &Base) -> Val {
    if line.waits {
        // ч. 2 ст. 136 КЗпП: the order is not executed until the days of the notice have passed, so
        // nothing is taken this month (the dates are in the note of the row).
        let zero = zero_t(c);
        return c.because(zero, || Reason::new(r::DEDUCTION_DAMAGE_NOTICE));
    }
    if line.is_debt() {
        return debt_claim_t(c, line, net);
    }

    let due = due_t(c, line, net, line.due_trace.as_ref(), line.due);
    if line.carried.is_zero() {
        due
    } else {
        let carried = c.amount("carried", line.carried, registered(line.order));
        c.add(&due, &carried)
    }
}

fn debt_claim_t(c: &mut Calc, line: &LineDue<'_>, net: &Base) -> Val {
    let o = line.order;
    let total = c.amount("debtTotal", o.debt_total, || o.source("debtTotal"));
    let before = c.amount("withheldBefore", line.prev_withheld, registered(o));
    let left = c.sub_nonzero(&total, &before);
    let left = non_negative_t(c, &left);
    let part = match &line.income_due {
        Some((amount, traced)) => due_t(c, line, net, traced.as_ref(), *amount),
        None if has_monthly_part(o) => c.amount("amount", o.amount, || o.source("amount")),
        None => return left,
    };
    if left.decimal() < part.decimal() {
        let m = c.min(&part, &left);
        c.because(m, || {
            Reason::new(r::DEDUCTION_DEBT_REMAINDER)
                .param("debtTotal", o.debt_total)
                .param("withheldBefore", line.prev_withheld)
        })
    } else {
        part
    }
}

/// The amount due by the order: its own trace, the percent of the net, or the sum of the order.
fn due_t(
    c: &mut Calc,
    line: &LineDue<'_>,
    net: &Base,
    traced: Option<&Trace>,
    amount: Amount,
) -> Val {
    let o = line.order;
    match (traced, line.due_percent) {
        (Some(t), _) => c.child("due", Some(t.clone()), amount),
        (None, Some(pct)) => {
            let base = net.child(c, "net");
            let pct = c.percent("percent", pct.value(), || o.source("percent"));
            rules::percent_of_t(c, &base, &pct)
        }
        (None, None) => c.amount("due", amount, || o.source("amount")),
    }
}

/// What is left of `v` after the separate payments of the month already withheld part of the
/// month's amount, not less than zero (reason `DEDUCTION_INTERIM_WITHHELD`).
pub(super) fn less_interim_t(c: &mut Calc, line: &LineDue<'_>, v: &Val) -> Val {
    let w = c.amount(
        "interimWithheld",
        line.interim_withheld,
        registered(line.order),
    );
    let rest = c.sub(v, &w);
    let rest = non_negative_t(c, &rest);
    c.because(rest, || {
        Reason::new(r::DEDUCTION_INTERIM_WITHHELD).param("interimWithheld", line.interim_withheld)
    })
}

/// The movements of the deductions register of an order as the source of an operand.
pub(super) fn registered(o: &DeductionOrder) -> impl Fn() -> Source + Copy {
    let order = o.id;
    move || Source::register(DEDUCTIONS_REGISTER).filter("order", order)
}
