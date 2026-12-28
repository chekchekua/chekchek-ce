//! The deductions of the monthly payroll ([`compute`]).

use std::collections::HashMap;

use chrono::NaiveDate;
use module_sdk_ledger::explain::Explain;
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::kernel::trace::{Calc, DocRef, Source, Trace, Val};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Ref};
use rust_decimal_macros::dec;

use super::alimony::{alimony_minimum_t, child_minimum};
use super::base::{
    Base, Earnings, EmployeeRows, SourceRow, accrued_t, paid_ahead, payment_base, tax_field,
    taxes_t,
};
use super::due::{Due, LineDue, add_note, debt_of_income, part_of_debt};
use super::from_date::{self, FromBases, RowsOn};
use super::limits::{Limited, Payment};
use super::orders::{active_orders, alimony_balance, history_by_month};
use super::protected::{Protected, with_alimony};
use super::traces::{carried_trace, interim_withheld_trace};
use super::{DeductionLine, DeductionOrder, part_month};
use crate::model::changed_rules::WRIT_PROTECTED_INCOME;
use crate::model::policy::{POLICY_KEY, PayrollPolicy};
use crate::payroll::calc::taxes::EmployeeTaxes;
use crate::payroll::calc::{AccrualRow, Env, T_ACCRUALS};
use crate::payroll::documents::deduction_order::{
    DeductionKind, DeductionMethod, damage_executable_from,
};
use crate::payroll::documents::interim::InterimDoc;
use crate::payroll::domain::rules::deductions::deduction_reasons as r;
use crate::payroll::domain::rules::{self, DeductionGroup, DeductionLimits};
use crate::payroll::explain::deductions as rule;
use crate::payroll::model::rates::{StaffRates, deduction_limits};
use crate::payroll::registers::payroll_accruals::history_bound;

/// The monthly payroll the deductions are computed for: its rows, the separate accrual documents of
/// the month and the taxes of its employees.
pub struct PayrollMonth<'a> {
    pub env: &'a Env<'a>,
    pub doc: &'a Document,
    pub p: Period,
    pub rows: &'a [AccrualRow],
    pub interim: &'a [InterimDoc],
    pub taxes: &'a HashMap<Id, EmployeeTaxes>,
    pub rates: &'a StaffRates<'a>,
}

/// The month's deductions for the employees whose taxes were computed.
pub fn compute(month: &PayrollMonth<'_>) -> Result<Vec<DeductionLine>> {
    let env = month.env;
    let with_taxes: Vec<Id> = month.taxes.keys().copied().collect();
    let orders = active_orders(env.ctx, &env.org, &with_taxes, month.p)?;
    if orders.is_empty() {
        return Ok(Vec::new());
    }

    let facts = MonthFacts::read(month)?;
    let mut out = Vec::new();
    for emp in employees_of(&orders) {
        let mine = orders.iter().filter(|o| o.employee == emp);
        let wages = Wages::of(month, emp)?;
        let payment = facts.payment(&wages, with_alimony(mine));
        let mut lines = Vec::new();
        for o in orders.iter().filter(|o| o.employee == emp) {
            lines.push(facts.line(&wages, payment.net_of(o), o)?);
        }
        let limited = payment.limit(lines);
        for i in 0..limited.lines.len() {
            out.push(facts.deduction(&limited, i));
        }
    }
    Ok(out)
}

/// The employees of the orders, each once, in the order of their first order.
fn employees_of(orders: &[DeductionOrder]) -> Vec<Id> {
    let mut out: Vec<Id> = Vec::new();
    for o in orders {
        if !out.contains(&o.employee) {
            out.push(o.employee);
        }
    }
    out
}

/// An employee's wages of the month and their taxes: this payroll and the separate documents.
struct Wages<'a> {
    taxes: &'a EmployeeTaxes,
    rows: EmployeeRows,
    /// The protected income of each separate document.
    separate_protected: Vec<Protected>,
    /// The accruals of the month: of this payroll on its date, of the separate payments on theirs.
    groups: Vec<RowsOn<'a>>,
}

impl<'a> Wages<'a> {
    fn of(month: &PayrollMonth<'a>, emp: Id) -> Result<Self> {
        let (kinds, rates) = (&month.env.kinds, &month.rates.of_id(&emp)?);
        let mut rows = EmployeeRows::of(kinds, rates, month.rows, emp)?;
        for d in month.interim {
            rows.add(kinds, rates, &d.rows)?;
        }
        let mut separate_protected = vec![Protected::default(); month.interim.len()];
        if month.env.acts(&WRIT_PROTECTED_INCOME, month.p)? {
            let of = |rows: &[AccrualRow]| Protected::of(month.env.ctx, kinds, rows, emp);
            rows.protected = of(month.rows)?;
            for (d, separate) in month.interim.iter().zip(&mut separate_protected) {
                *separate = of(&d.rows)?;
                rows.protected.add(*separate);
            }
        }
        Ok(Wages {
            taxes: &month.taxes[&emp],
            rows,
            separate_protected,
            groups: std::iter::once((month.rows, month.doc.date))
                .chain(month.interim.iter().map(|d| (d.rows.as_slice(), d.date)))
                .collect(),
        })
    }
}

impl Earnings for Wages<'_> {
    fn rows(&self) -> &EmployeeRows {
        &self.rows
    }

    fn accrued_t(&self, c: &mut Calc) -> Val {
        accrued_t(c, self.taxes)
    }

    fn taxes_t(&self, c: &mut Calc) -> Vec<Val> {
        taxes_t(c, self.taxes)
    }

    fn taxable_t(&self, c: &mut Calc) -> Val {
        let base = self.rows.sums.pdfo_base;
        if !base.is_positive() {
            return self.accrued_t(c);
        }
        let taxes = self.taxes;
        let base = c.amount("pdfoBase", base, || {
            if base == taxes.pdfo_base {
                tax_field(taxes.row, "pdfoBase")
            } else {
                Source::rows(T_ACCRUALS, self.rows.rows).filter("employee", self.rows.emp)
            }
        });
        let accrued = self.accrued_t(c);
        if accrued.decimal() < base.decimal() {
            c.min(&base, &accrued)
        } else {
            base
        }
    }
}

/// What the deductions of all the employees of the month read once.
struct MonthFacts<'a> {
    month: &'a PayrollMonth<'a>,
    ex: Explain<'a>,
    /// The percent of the trade union dues of the accounting policy and the date of the record
    /// that set it (the source of a trace; read only while recording is on).
    union_dues: Percent,
    union_dues_from: Option<NaiveDate>,
    limits: DeductionLimits,
    bound: MomentBound,
    /// What the separate payments of the month (a vacation, a dismissal, a vacation compensation)
    /// withheld under each order: the payroll computes the month's amount from the whole income of
    /// the month and withholds only the rest.
    interim_parts: HashMap<Id, Vec<SourceRow>>,
    /// The separate payments, left out of the history of an order: their part is `interim_parts`.
    interim_ids: Vec<Id>,
    /// The wages of the month paid before the payroll (an advance entered by hand), by employee.
    ahead: HashMap<Id, Vec<SourceRow>>,
}

impl<'a> MonthFacts<'a> {
    fn read(month: &'a PayrollMonth<'a>) -> Result<Self> {
        let (env, p) = (month.env, month.p);
        let ex = env.ctx.explain();
        let policy = env.policy(p)?;
        let union_dues_from = if ex.is_on() {
            let record = env.ctx.policy_record(&env.org, p.last_day())?;
            // The edition that set the option (its value is read by the typed reader).
            record.set_from::<PayrollPolicy>(PayrollPolicy::F.union_dues_percent.name())
        } else {
            None
        };
        let mut interim_parts: HashMap<Id, Vec<SourceRow>> = HashMap::new();
        for d in month.interim {
            for (row, l) in d.deductions.iter().enumerate() {
                interim_parts.entry(l.order).or_default().push(SourceRow {
                    doc: DocRef::new(d.id, d.doc_type.clone(), d.number.clone(), d.date),
                    row,
                    amount: l.withheld,
                });
            }
        }
        Ok(MonthFacts {
            month,
            ex,
            union_dues: Percent::new(policy.union_dues_percent.value()),
            union_dues_from,
            // ст. 128 КЗпП limits each payment of wages: the shares in force at the end of the month
            limits: deduction_limits(env.ctx, p.last_day())?,
            bound: history_bound(month.doc),
            interim_parts,
            interim_ids: month.interim.iter().map(|d| d.id).collect(),
            ahead: paid_ahead(env.ctx, month.doc, p)?,
        })
    }

    /// The payment of the payroll to the employee of `wages`. [`rules::PAYROLL_LIMIT_BASE`] chooses:
    /// (а) the rest of the month's amounts, after the separate payments, within the limits of the
    /// wages this payroll pays; (б) the month's amounts within the limits of the month's net, with
    /// the part of the separate payments taken out after them.
    fn payment(&self, wages: &Wages<'_>, with_alimony: bool) -> Payment<'_> {
        let emp = wages.rows.emp;
        let net = wages.net(self.ex);
        let protected = wages.rows.protected;
        let levied = wages.levied(self.ex, &net, protected.all);
        let of_arrears = protected.spared_by(DeductionGroup::AlimonyDebt).all;
        let ahead = match self.ahead.get(&emp) {
            Some(rows) => rows.as_slice(),
            // Nothing of the month was paid before the payroll.
            None => &[],
        };
        let base_without = |part: &dyn Fn(&Protected) -> Amount| {
            payment_base(
                self.ex,
                wages,
                self.month.interim,
                &wages.separate_protected,
                part,
                ahead,
                &wages.levied(self.ex, &net, part(&protected)),
            )
        };
        let ceiling = |p: &Protected| p.of_ceiling(with_alimony);
        Payment {
            ctx: self.month.env.ctx,
            emp,
            limits: &self.limits,
            limits_on: self.month.p.last_day(),
            limit_base: base_without(&ceiling),
            levied_limit_base: (ceiling(&protected) != protected.all)
                .then(|| base_without(&|p: &Protected| p.all)),
            levied_arrears: wages.levied(self.ex, &net, of_arrears),
            net,
            levied,
            rest_of_month: rules::PAYROLL_LIMIT_BASE == rules::PayrollLimitBase::OwnPayment,
        }
    }

    /// The line of an order before the limits.
    fn line<'o>(
        &self,
        wages: &Wages<'_>,
        net: &Base,
        o: &'o DeductionOrder,
    ) -> Result<LineDue<'o>> {
        let env = self.month.env;
        let months = history_by_month(
            env.ctx,
            &env.org,
            Ref::new(o.employee),
            Ref::new(o.id),
            self.bound,
            Some(AnyDocRef(self.month.doc.id)),
            &self.interim_ids,
        )?;
        let from = if from_date::may_cut(o, &wages.groups) {
            let rates = self.month.rates.of_id(&o.employee)?;
            FromBases::of(env, &rates, wages, &wages.groups, o)?
        } else {
            None
        };

        let mut line = LineDue::new(o, self.due(wages, net, o, from.as_ref())?);
        line.prev_due = months.values().map(|m| m.0).sum();
        line.prev_withheld = months.values().map(|m| m.1).sum();
        line.interim_withheld = match self.interim_parts.get(&o.id) {
            Some(parts) => parts.iter().map(|part| part.amount).sum(),
            // No separate payment of the month withheld under the order.
            None => Amount::ZERO,
        };
        if let Some(note) = self.damage_wait(o)? {
            line.waits = true;
            line.note = note;
        }

        if line.is_debt() {
            claim_of_debt(&mut line);
        } else {
            // The current alimony: the shortfalls of the months without the overpayments of the
            // others, from the last calculation of the executor.
            line.balance = o
                .kind
                .is_alimony()
                .then(|| alimony_balance(o, &months, self.month.p));
            line.carried = match &line.balance {
                Some((balance, _)) => balance.arrears,
                None => (line.prev_due - line.prev_withheld).max_of(Amount::ZERO),
            };
            line.claim = line.due + line.carried;
        }
        Ok(line)
    }

    /// The month's amount due of an order; `from` are its bases when the month has earnings before
    /// its «Утримувати з» date.
    fn due(
        &self,
        wages: &Wages<'_>,
        net: &Base,
        o: &DeductionOrder,
        from: Option<&FromBases>,
    ) -> Result<Due> {
        let ex = self.ex;
        Ok(match (o.kind, o.method) {
            (DeductionKind::UnionDues, _) => self.union_dues(wages, o, from),
            (DeductionKind::AlimonyShare, _) | (_, DeductionMethod::Share) => {
                let base = match from {
                    Some(from) => from.share.clone(),
                    None if o.kind.group().spares_protected_income() => {
                        wages.share_base(ex, wages.rows.protected.in_alimony)
                    }
                    None => alimony_base(ex, wages),
                };
                Due::share(ex, o, &base, |c| self.guaranteed_minimum_t(c, o))?
            }
            (_, DeductionMethod::Percent) => Due::percent(ex, o, o.percent_of_income()?, net, from),
            (_, DeductionMethod::Total) => Due::sum(net, o.amount.max_of(o.debt_total)),
            (DeductionKind::AlimonyFixed, DeductionMethod::Fixed) => {
                Due::fixed_alimony(ex, o, net, self.month.p)
            }
            (_, DeductionMethod::Fixed) => Due::sum(net, o.amount),
        })
    }

    /// The trade union dues (`payroll.union_dues`): the percent of the order, or of the accounting
    /// policy, of the accrued wages.
    fn union_dues(&self, wages: &Wages<'_>, o: &DeductionOrder, from: Option<&FromBases>) -> Due {
        let base = match from {
            Some(from) => from.accrued.clone(),
            None => {
                let mut c = self.ex.calc();
                let v = wages.accrued_t(&mut c);
                Base::finish(c, &v)
            }
        };
        let mut c = self.ex.calc();
        let base_v = base.child(&mut c, "base");
        let (pct, pct_v) = match o.percent {
            Some(pct) => (
                pct,
                c.percent("percent", pct.value(), || o.source("percent")),
            ),
            None => {
                c.note(r::UNION_DUES_BY_POLICY);
                let v = c.percent("percent", self.union_dues.value(), || {
                    Source::policy(POLICY_KEY, "unionDuesPercent", self.union_dues_from)
                });
                (self.union_dues, v)
            }
        };
        let due = rules::percent_of_t(&mut c, &base_v, &pct_v);
        debug_assert_eq!(
            due.amount(),
            Amount::new(base.amount.decimal() * pct.value() / dec!(100))
        );
        Due {
            note: rule::union_dues_note(pct.value(), base.amount),
            amount: due.amount(),
            trace: c.finish(rule::UNION_DUES, &due),
            percent: None,
            base,
        }
    }

    /// The guaranteed minimum of the children of an order of alimony that asks for it, for the days
    /// the order is in force in the month.
    fn guaranteed_minimum_t(&self, c: &mut Calc, o: &DeductionOrder) -> Result<Option<Val>> {
        if !(o.min_guaranteed && o.kind.is_alimony()) {
            return Ok(None);
        }
        let p = self.month.p;
        let mut children = Vec::new();
        for birth in &o.children {
            children.extend(child_minimum(self.month.env.ctx, *birth, p.last_day())?);
        }
        let minimum = alimony_minimum_t(c, &children);
        Ok(Some(part_month::part_t(c, minimum, o, p)))
    }

    /// ч. 2 ст. 136 КЗпП: an order for damage is executed no earlier than seven days after the
    /// employee is notified (`payroll.damage_notice_days`). A payroll dated earlier withholds
    /// nothing under it, and the debt waits for the next month: the note that says so.
    fn damage_wait(&self, o: &DeductionOrder) -> Result<Option<String>> {
        let (DeductionKind::Damage136, Some(notified)) = (o.kind, o.notified_on) else {
            return Ok(None);
        };
        let from = damage_executable_from(self.month.env.ctx, notified)?
            .filter(|from| self.month.doc.date < *from);
        Ok(from.map(|from| {
            format!(
                "Розпорядження звертається до виконання не раніше {} — сім днів з дня повідомлення працівника {} (ч. 2 ст. 136 КЗпП)",
                module_sdk_ledger::kernel::format_date_ua(from),
                module_sdk_ledger::kernel::format_date_ua(notified),
            )
        }))
    }

    /// The deduction of line `i` within the limits.
    fn deduction(&self, limited: &Limited<'_, '_>, i: usize) -> DeductionLine {
        let line = &limited.lines[i];
        let took = limited.result.withheld[i];
        let withheld = if limited.rest_of_month() {
            took
        } else {
            (took - line.interim_withheld).max_of(Amount::ZERO)
        };
        // The payments of the month may have withheld more than the month's amount (the first half
        // of a month whose wages were then reversed); nothing is left then.
        let left = if line.is_debt() {
            line.remaining_before
        } else {
            line.due + line.carried
        };
        DeductionLine {
            carried: line.carried,
            interim_withheld: line.interim_withheld,
            remaining: (left - line.interim_withheld - withheld).max_of(Amount::ZERO),
            note: self.note(limited, i, withheld),
            traces: self.traces(limited, i, withheld),
            ..DeductionLine::new(line, line.due, withheld)
        }
    }

    /// The note of a line: how the amount was counted, the limit that cut it, what the separate
    /// payments withheld, and the alimony withheld above the amount due.
    fn note(&self, limited: &Limited<'_, '_>, i: usize, withheld: Amount) -> String {
        let line = &limited.lines[i];
        let mut note = line.note.clone();
        let carried = limited.claims[i].due - limited.result.withheld[i];
        if carried.is_positive() && line.order.kind.group() != DeductionGroup::Voluntary {
            add_note(&mut note, &self.cut_note(limited, i, carried));
        }
        if !line.interim_withheld.is_zero() {
            add_note(
                &mut note,
                &rule::interim_withheld_note(line.interim_withheld, withheld),
            );
        }
        // Alimony withheld above the amount due (the separate payments of a month whose earnings
        // were then reduced) is not returned (ст. 1215 ЦК) and the program sets it off neither
        // against the current alimony nor against the arrears (ст. 602 ЦК) — never silently: the
        // note names it until the executor's calculation of the arrears.
        if let Some((balance, _)) = &line.balance {
            let over = balance
                .after(line.due, line.interim_withheld + withheld)
                .overpaid;
            if over.is_positive() {
                add_note(&mut note, &rule::alimony_overpaid_note(over));
            }
        }
        note
    }

    fn cut_note(&self, limited: &Limited<'_, '_>, i: usize, carried: Amount) -> String {
        let result = &limited.result;
        match &result.shared[i] {
            Some(shared) => rule::shared_note(shared.pool, shared.members.len(), carried),
            None => rule::cut_note(
                self.month.env.ctx.app(),
                result.limited_by[i].as_ref(),
                result.ceiling_rate.decimal(),
                limited.limit_base(),
                carried,
            ),
        }
    }

    fn traces(
        &self,
        limited: &Limited<'_, '_>,
        i: usize,
        withheld: Amount,
    ) -> Vec<(&'static str, Trace)> {
        if !self.ex.is_on() {
            return Vec::new();
        }
        let line = &limited.lines[i];
        let mut out = limited.due_traces(i);
        out.extend(carried_trace(self.ex, line).map(|t| ("carried", t)));
        if let Some(parts) = self.interim_parts.get(&line.order.id) {
            out.extend(interim_withheld_trace(self.ex, parts).map(|t| ("interimWithheld", t)));
        }
        out.extend(limited.withheld_trace(i, withheld));
        out
    }
}

/// The alimony base of the month ([`Earnings::alimony`]), checked against the plain formula.
fn alimony_base(ex: Explain<'_>, wages: &Wages<'_>) -> Base {
    let base = wages.alimony(ex);
    debug_assert_eq!(base.amount, {
        let (sums, t) = (&wages.rows.sums, wages.taxes);
        let accrued = t.accrued + t.other_accrued;
        let withheld = t.pdfo + t.other_pdfo + t.military_levy + t.other_military_levy;
        let taxable = if sums.pdfo_base.is_positive() {
            sums.pdfo_base.min_of(accrued)
        } else {
            accrued
        };
        if taxable.is_positive() && sums.alimony_base.is_positive() {
            sums.alimony_base
                - Amount::new(
                    withheld.decimal() * sums.alimony_base.min_of(taxable).decimal()
                        / taxable.decimal(),
                )
        } else {
            Amount::ZERO
        }
    });
    base
}

/// The claim of a debt: its monthly part (a share or a percent of the month's income, a fixed sum,
/// or the whole debt), not more than what was left of it before the separate payments of the month.
fn claim_of_debt(line: &mut LineDue<'_>) {
    let o = line.order;
    let due_trace = line.due_trace.take();
    line.income_due = debt_of_income(o).then_some((line.due, due_trace));
    line.remaining_before = (o.debt_total - line.prev_withheld).max_of(Amount::ZERO);
    line.claim = if line.waits {
        Amount::ZERO
    } else if let Some((part, _)) = &line.income_due {
        part.min_of(line.remaining_before)
    } else {
        part_of_debt(o, line.remaining_before)
    };
    line.due = line.claim;
}
