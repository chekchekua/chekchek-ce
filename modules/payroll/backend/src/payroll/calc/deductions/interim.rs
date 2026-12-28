//! The deductions withheld from a separate payment of income before the monthly payroll (the
//! vacation pay, the sums of a dismissal, the compensation of a vacation): [`compute_interim`].

use std::cell::OnceCell;

use module_sdk_ledger::explain::Explain;
use module_sdk_ledger::kernel::trace::{Calc, Trace, Val};
use module_sdk_ledger::kinds;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::acts_on;
use module_sdk_ledger::typed::{AnyDocRef, Ref, RegisterRecord};

use super::base::{Base, Earnings, EmployeeRows, tax_field};
use super::due::{Due, LineDue, add_note, part_of_debt, per_payment, per_payment_sum};
use super::from_date::{self, FromBases, RowsOn};
use super::limits::{Limited, Payment};
use super::orders::{active_orders, history, order_movements};
use super::protected::{Protected, with_alimony};
use super::traces::rest_due_trace;
use super::{DeductionLine, DeductionOrder, part_month};
use crate::model::changed_rules::WRIT_PROTECTED_INCOME;
use crate::payroll::calc::{AccrualRow, Env};
use crate::payroll::documents::deduction_order::{DeductionKind, DeductionMethod};
use crate::payroll::documents::interim::InterimTaxes;
use crate::payroll::domain::rules::DeductionGroup;
use crate::payroll::explain::deductions as rule;
use crate::payroll::model::catalogs::accrual_kind::Kinds;
use crate::payroll::model::rates::{StaffRates, deduction_limits};
use crate::payroll::registers::payroll_accruals::history_bound;
use crate::payroll::registers::payroll_deductions::DeductionMove;

/// The deductions withheld from a separate payment of the income before the monthly payroll: the
/// vacation pay paid before the vacation, the compensation of a vacation, the amounts of a
/// dismissal (Закон № 1404-VIII ст. 69 ч. 1: the deductions are transferred «у строк, встановлений
/// для здійснення зазначених виплат боржнику»; ст. 70 ч. 3, КЗпП ст. 128 ч. 1: the limits apply
/// «під час кожної виплати»).
///
/// The orders are those of [`per_payment`] and [`per_payment_sum`] in force on the date of the
/// payment. The base is the income of the payment after its PDFO and military levy (ст. 70 ч. 1);
/// for alimony it is the income of Перелік № 146 after the taxes attributable to it. For an order
/// [`per_payment`] the amount due is the share or the percent of the base, without the guaranteed
/// minimum of the children (the minimum is monthly: the monthly payroll raises the month's amount
/// to it). The limits are those of [`rules::limit_deductions`] on the payment's net. `rows` and
/// `taxes` are the accruals and the withholdings of the payment (the tables `accruals` and `taxes`
/// of `doc`, in their order).
///
/// [`rules::limit_deductions`]: crate::payroll::domain::rules::limit_deductions
pub fn compute_interim(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    kinds: &Kinds,
    rates: &StaffRates<'_>,
    rows: &[AccrualRow],
    taxes: &[InterimTaxes],
) -> Result<Vec<DeductionLine>> {
    let month = Period::of(doc.date).last_day();
    let protects = acts_on(ctx, &doc.org, &WRIT_PROTECTED_INCOME, month)?;
    compute_interim_by(ctx, doc, kinds, rates, (rows, taxes), protects)
}

/// [`compute_interim`] of the `payment` (its rows and their taxes) by the changed rule
/// [`WRIT_PROTECTED_INCOME`] (`protects`) or by the former one.
pub(crate) fn compute_interim_by(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    kinds: &Kinds,
    rates: &StaffRates<'_>,
    payment: (&[AccrualRow], &[InterimTaxes]),
    protects: bool,
) -> Result<Vec<DeductionLine>> {
    let (rows, taxes) = payment;
    let day = doc.date;
    let employees: Vec<Id> = taxes.iter().map(|t| t.employee).collect();
    let orders: Vec<DeductionOrder> = active_orders(ctx, &doc.org, &employees, Period::of(day))?
        .into_iter()
        .filter(|o| {
            o.from <= day && o.to.is_none_or(|t| day <= t) && (per_payment(o) || per_payment_sum(o))
        })
        .collect();
    if orders.is_empty() {
        return Ok(Vec::new());
    }

    let separate = SeparatePayment {
        ctx,
        doc,
        rates,
        groups: [(rows, day)],
        env: OnceCell::new(),
    };
    // ст. 128 КЗпП, ст. 70 ч. 3: the shares in force on the day of the payment
    let limits = deduction_limits(ctx, day)?;
    let mut out = Vec::new();
    for (row, taxes) in taxes.iter().enumerate() {
        let emp = taxes.employee;
        let mine: Vec<&DeductionOrder> = orders.iter().filter(|o| o.employee == emp).collect();
        if mine.is_empty() {
            continue;
        }
        let rates = rates.of_id(&emp)?;
        let mut own = EmployeeRows::of(kinds, &rates, rows, emp)?;
        if protects {
            own.protected = Protected::of(ctx, kinds, rows, emp)?;
        }
        let wages = PaymentWages {
            taxes,
            row,
            rows: own,
        };
        let net = wages.net(ctx.explain());
        let protected = wages.rows.protected;
        let of_ceiling = protected.of_ceiling(with_alimony(mine.iter().copied()));
        let levied = wages.levied(ctx.explain(), &net, protected.all);
        let of_arrears = protected.spared_by(DeductionGroup::AlimonyDebt).all;
        let payment = Payment {
            ctx,
            emp,
            limits: &limits,
            limits_on: day,
            limit_base: wages.levied(ctx.explain(), &net, of_ceiling),
            levied_limit_base: (of_ceiling != protected.all).then(|| levied.clone()),
            levied_arrears: wages.levied(ctx.explain(), &net, of_arrears),
            net,
            levied,
            // A sum is withheld as the rest of the month after the payments before this one.
            rest_of_month: true,
        };
        let mut lines = Vec::new();
        for o in mine {
            lines.extend(separate.line(&wages, payment.net_of(o), o)?);
        }
        let limited = payment.limit(lines);
        for i in 0..limited.lines.len() {
            out.push(deduction(ctx.explain(), &limited, i));
        }
    }
    Ok(out)
}

/// An employee's wages in the payment and their taxes: the row `row` of the table `taxes`.
struct PaymentWages<'a> {
    taxes: &'a InterimTaxes,
    row: usize,
    rows: EmployeeRows,
}

impl Earnings for PaymentWages<'_> {
    fn rows(&self) -> &EmployeeRows {
        &self.rows
    }

    fn accrued_t(&self, c: &mut Calc) -> Val {
        c.amount("accrued", self.taxes.accrued, || {
            tax_field(self.row, "accrued")
        })
    }

    fn taxes_t(&self, c: &mut Calc) -> Vec<Val> {
        let row = self.row;
        vec![
            c.amount("pdfo", self.taxes.pdfo, || tax_field(row, "pdfo")),
            c.amount("militaryLevy", self.taxes.military_levy, || {
                tax_field(row, "militaryLevy")
            }),
        ]
    }

    fn taxable_t(&self, c: &mut Calc) -> Val {
        let accrued = self.accrued_t(c);
        let base = self.rows.sums.pdfo_base;
        if !base.is_positive() {
            return accrued;
        }
        let base = c.amount("pdfoBase", base, || tax_field(self.row, "pdfoBase"));
        if accrued.decimal() < base.decimal() {
            c.min(&base, &accrued)
        } else {
            base
        }
    }
}

/// The payment the lines are computed for.
struct SeparatePayment<'a> {
    ctx: &'a dyn module_sdk_ledger::BoundedReads,
    doc: &'a Document,
    rates: &'a StaffRates<'a>,
    groups: [RowsOn<'a>; 1],
    /// The calendar and the employment for the salary from the date «Утримувати з»
    /// ([`FromBases`]), read for the first order that needs them.
    env: OnceCell<Env<'a>>,
}

impl<'a> SeparatePayment<'a> {
    fn env(&self) -> Result<&Env<'a>> {
        if let Some(env) = self.env.get() {
            return Ok(env);
        }
        let env = Env::load(self.ctx, self.doc.org)?;
        Ok(self.env.get_or_init(|| env))
    }

    /// The month of the payment.
    fn month(&self) -> Period {
        Period::of(self.doc.date)
    }

    /// The line of an order before the limits; `None` when nothing is due from this payment.
    fn line<'o>(
        &self,
        wages: &PaymentWages<'_>,
        net: &Base,
        o: &'o DeductionOrder,
    ) -> Result<Option<LineDue<'o>>> {
        let from = if from_date::may_cut(o, &self.groups) {
            let rates = self.rates.of_id(&o.employee)?;
            FromBases::of(self.env()?, &rates, wages, &self.groups, o)?
        } else {
            None
        };
        let due = self.due(wages, net, o, from.as_ref())?;
        if per_payment_sum(o) {
            self.rest_of_sum(o, due)
        } else {
            self.part_of_income(o, due)
        }
    }

    /// The amount due from this payment.
    fn due(
        &self,
        wages: &PaymentWages<'_>,
        net: &Base,
        o: &DeductionOrder,
        from: Option<&FromBases>,
    ) -> Result<Due> {
        let ex = self.ctx.explain();
        Ok(match (o.kind, o.method) {
            (DeductionKind::AlimonyShare, _) | (_, DeductionMethod::Share) => {
                let base = match from {
                    Some(from) => from.share.clone(),
                    None if o.kind.group().spares_protected_income() => {
                        wages.share_base(ex, wages.rows.protected.in_alimony)
                    }
                    None => wages.alimony(ex),
                };
                // The guaranteed minimum is a monthly one: the monthly payroll applies it.
                Due::share(ex, o, &base, |_| Ok(None))?
            }
            (_, DeductionMethod::Percent) => Due::percent(ex, o, o.percent_of_income()?, net, from),
            // A fixed sum of alimony in a month the order covers only part of is taken for the days
            // in force, as the payroll claims it.
            (DeductionKind::AlimonyFixed, DeductionMethod::Fixed)
                if part_month::days_in_force(o, self.month()).is_some() =>
            {
                Due::fixed_alimony(ex, o, net, self.month())
            }
            (_, DeductionMethod::Fixed | DeductionMethod::Total) => Due::sum(net, o.amount),
        })
    }

    /// The line of a writ as a sum ([`per_payment_sum`]): the month's amount of the order (the
    /// payroll's claim) less what the earlier payments of the month withheld. The claim is a fixed
    /// sum; a fixed part of a debt or the whole debt, not more than what was left of it at the start
    /// of the month.
    fn rest_of_sum<'o>(&self, o: &'o DeductionOrder, due: Due) -> Result<Option<LineDue<'o>>> {
        let (before, in_month) = self.history_of_month(Ref::new(o.employee), Ref::new(o.id))?;
        let mut line = LineDue::new(o, due);
        line.prev_withheld = before;
        line.interim_withheld = in_month;
        if line.is_debt() {
            line.remaining_before = (o.debt_total - before).max_of(Amount::ZERO);
            line.claim = part_of_debt(o, line.remaining_before);
        }
        Ok((!line.rest_of_month().is_zero()).then_some(line))
    }

    /// The line of a writ in a share or a percent of the income ([`per_payment`]); `None` for an
    /// income outside its base. The arrears are not more than what is left of the debt.
    fn part_of_income<'o>(&self, o: &'o DeductionOrder, due: Due) -> Result<Option<LineDue<'o>>> {
        let mut line = LineDue::new(o, due);
        if line.due.is_zero() {
            return Ok(None);
        }
        if line.is_debt() {
            let (_, before) = history(
                self.ctx,
                &self.doc.org,
                Ref::new(o.employee),
                Ref::new(o.id),
                history_bound(self.doc),
                Some(AnyDocRef(self.doc.id)),
                &[],
            )?;
            let left = (o.debt_total - before).max_of(Amount::ZERO);
            if left.is_zero() {
                return Ok(None);
            }
            line.income_due = Some((line.due, line.due_trace.take()));
            line.prev_withheld = before;
            line.remaining_before = left;
            line.claim = line.due.min_of(left);
            line.due = line.claim;
        }
        Ok(Some(line))
    }

    /// What was withheld for an order before the document: before its month and within it (the
    /// payments of the month before the document: the first half of the month, a vacation pay). A
    /// separate payment withholds a sum as the rest of what is due for the month.
    fn history_of_month(
        &self,
        employee: Ref<kinds::Employee>,
        order: Ref<DeductionOrder>,
    ) -> Result<(Amount, Amount)> {
        let month = self.month();
        let bound = history_bound(self.doc);
        let list = order_movements(self.ctx, &self.doc.org, employee, order, bound)?;
        let (mut before, mut in_month) = (Amount::ZERO, Amount::ZERO);
        for m in list.iter().filter(|m| m.recorder_id != self.doc.id) {
            let r = DeductionMove::from_reg_row(&m.row)?;
            let w = if m.sign < 0 { -r.withheld } else { r.withheld };
            if r.action_period == month {
                in_month += w;
            } else {
                before += w;
            }
        }
        Ok((before, in_month))
    }
}

/// The deduction of line `i` within the limits of the payment. Its row has no column of the debt
/// left: the monthly payroll shows it.
fn deduction(ex: Explain<'_>, limited: &Limited<'_, '_>, i: usize) -> DeductionLine {
    let line = &limited.lines[i];
    let withheld = limited.result.withheld[i];
    // What is due from this payment (for a sum, the rest of the month).
    let due = limited.claims[i].due;

    let mut note = line.note.clone();
    if !line.interim_withheld.is_zero() {
        add_note(
            &mut note,
            &rule::interim_rest_note(line.interim_withheld, due),
        );
    }
    if withheld < due {
        // What the limits of this payment cut is not lost: the monthly payroll computes the month's
        // amount and withholds the rest within the month's limits.
        add_note(&mut note, &rule::interim_cut_note(due - withheld));
    }
    DeductionLine {
        note,
        traces: traces(ex, limited, i, withheld),
        ..DeductionLine::new(line, due, withheld)
    }
}

fn traces(
    ex: Explain<'_>,
    limited: &Limited<'_, '_>,
    i: usize,
    withheld: Amount,
) -> Vec<(&'static str, Trace)> {
    if !ex.is_on() {
        return Vec::new();
    }
    let line = &limited.lines[i];
    let mut out = limited.due_traces(i);
    // The due of a sum is the rest of the month. The part of a month explains itself while no payment
    // before this one withheld anything.
    let explained = line.due_trace.is_some() && line.interim_withheld.is_zero();
    if per_payment_sum(line.order) && !explained {
        out.retain(|(field, _)| *field != "due");
        out.extend(rest_due_trace(ex, line, limited.net_of(i)).map(|t| ("due", t)));
    }
    out.extend(limited.withheld_trace(i, withheld));
    out
}
