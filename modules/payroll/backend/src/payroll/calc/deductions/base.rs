//! The bases of the deductions of a payment of wages: the net after the taxes, the alimony base
//! after the taxes attributable to it ([`Earnings`], [`Base`]), and the base of the limits of the
//! monthly payroll — the wages it pays itself ([`payment_base`]), without the first half of the
//! month, the separate payments and the wages of the month paid ahead without an accrual
//! ([`paid_ahead`]).

use std::collections::HashMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::explain::Explain;
use module_sdk_ledger::kernel::trace::{Calc, DocRef, Source, Trace, Unit, Val};
use module_sdk_ledger::prelude::*;

use super::protected::Protected;
use crate::payroll::calc::taxes::{EmployeeTaxes, IncomeSums};
use crate::payroll::calc::{AccrualRow, T_ACCRUALS, T_TAXES};
use crate::payroll::documents::interim::{InterimDoc, InterimTaxes};
use crate::payroll::documents::salary_payment::{PAYMENT_DOC, PaymentLine, T_PAYMENTS, pay};
use crate::payroll::domain::rules;
use crate::payroll::domain::rules::deductions::deduction_reasons as r;
use crate::payroll::domain::rules::taxes::non_negative_t;
use crate::payroll::explain::deductions as rule;
use crate::payroll::model::catalogs::accrual_kind::Kinds;
use crate::payroll::model::rates::Rates;
use crate::payroll::registers::payroll_accruals::history_bound;

/// A base of the deductions with its trace (`payroll.deduction_base`).
#[derive(Debug, Clone)]
pub(super) struct Base {
    pub amount: Amount,
    pub trace: Option<Trace>,
}

impl Base {
    pub fn finish(c: Calc, v: &Val) -> Self {
        Base {
            amount: v.amount(),
            trace: c.finish(rule::DEDUCTION_BASE, v),
        }
    }

    /// The base as an operand of another calculation.
    pub fn child(&self, c: &mut Calc, name: &'static str) -> Val {
        c.child(name, self.trace.clone(), self.amount)
    }
}

/// An amount in a row of a document of the month.
pub(super) struct SourceRow {
    pub doc: DocRef,
    pub row: usize,
    pub amount: Amount,
}

impl SourceRow {
    /// The field `field` of the row of the table `table`, as the source of an operand.
    pub fn field(&self, table: &str, field: &str) -> Source {
        Source::document_field(self.doc.clone(), format!("{table}/{}/{field}", self.row))
    }
}

/// The accrual rows of an employee in a payment: their sums and their numbers (the sources of the
/// operands).
pub(super) struct EmployeeRows {
    pub emp: Id,
    pub sums: IncomeSums,
    pub rows: usize,
    pub alimony_rows: usize,
    pub protected: Protected,
}

impl EmployeeRows {
    pub fn of(kinds: &Kinds, rates: &Rates, rows: &[AccrualRow], emp: Id) -> Result<Self> {
        let own = || rows.iter().filter(|r| r.employee == emp);
        Ok(EmployeeRows {
            emp,
            sums: IncomeSums::of(kinds, rates, rows, &emp)?,
            rows: own().count(),
            alimony_rows: own().filter(|r| in_alimony_base(kinds, r)).count(),
            protected: Protected::default(),
        })
    }

    /// Adds the rows of a separate payment of the month. `rows` stays the number of the rows of the
    /// payroll itself.
    pub fn add(&mut self, kinds: &Kinds, rates: &Rates, rows: &[AccrualRow]) -> Result<()> {
        for r in rows.iter().filter(|r| r.employee == self.emp) {
            self.sums.add(kinds.require(&r.kind)?, r, rates);
            self.alimony_rows += usize::from(in_alimony_base(kinds, r));
        }
        Ok(())
    }
}

/// The earnings of an employee in a payment of wages and their taxes, as operands of the bases.
pub(super) trait Earnings {
    fn rows(&self) -> &EmployeeRows;

    fn accrued_t(&self, c: &mut Calc) -> Val;

    fn taxes_t(&self, c: &mut Calc) -> Vec<Val>;

    /// The taxable income, in which the alimony base takes its share of the taxes: the PDFO base,
    /// not above the accrued wages, or the accrued wages without a PDFO base.
    fn taxable_t(&self, c: &mut Calc) -> Val;

    /// The accrued wages less PDFO and the military levy.
    fn net(&self, ex: Explain<'_>) -> Base {
        let mut c = ex.calc();
        let accrued = self.accrued_t(&mut c);
        let taxes = self.taxes_t(&mut c);
        let v = rules::net_t(&mut c, &accrued, &taxes);
        Base::finish(c, &v)
    }

    /// The net the writs and the orders of the employer are taken from: `net` without the income no
    /// deduction is taken from (ст. 73 Закону № 1404-VIII, ст. 129 КЗпП).
    /// `protected` is that income: [`Protected::all`], or [`Protected::of_ceiling`] for the base of
    /// the limit of all the deductions.
    fn levied(&self, ex: Explain<'_>, net: &Base, protected: Amount) -> Base {
        if protected.is_zero() {
            return net.clone();
        }
        let mut c = ex.calc();
        let v = self.levied_t(&mut c, protected);
        Base::finish(c, &v)
    }

    /// The accrued wages without the `protected` income, less the taxes attributable to them.
    fn levied_t(&self, c: &mut Calc, protected: Amount) -> Val {
        let EmployeeRows { emp, rows, .. } = *self.rows();
        let accrued = self.accrued_t(c);
        let protected = c.amount("protectedIncome", protected, || {
            Source::rows(T_ACCRUALS, rows).filter("employee", emp)
        });
        let part = c.sub(&accrued, &protected);
        let taxes = self.taxes_t(c);
        let taxes = rules::taxes_sum_t(c, &taxes);
        let taxable = self.taxable_t(c);
        rules::part_after_taxes_t(c, &part, &taxes, &taxable, r::DEDUCTION_PROTECTED_INCOME)
    }

    /// The alimony base after the taxes attributable to it. They are split in proportion to the
    /// taxable income, so that untaxed income outside the base (the non-taxable part of the
    /// material aid, Перелік № 146, п. 12) takes no share of the taxes.
    fn alimony(&self, ex: Explain<'_>) -> Base {
        self.share_base(ex, Amount::ZERO)
    }

    /// The base of a deduction in a share of the earnings: the alimony base, for a writ other than
    /// the alimony without its `protected` income ([`Protected::in_alimony`]).
    fn share_base(&self, ex: Explain<'_>, protected: Amount) -> Base {
        let EmployeeRows {
            emp,
            sums,
            alimony_rows,
            ..
        } = self.rows();
        let mut c = ex.calc();
        let base = c.amount("alimonyBase", sums.alimony_base, || {
            Source::rows(T_ACCRUALS, *alimony_rows)
                .filter("employee", *emp)
                .filter("alimonyBase", "true")
        });
        let base = if protected.is_zero() {
            base
        } else {
            let protected = c.amount("protectedIncome", protected, || {
                Source::rows(T_ACCRUALS, *alimony_rows).filter("employee", *emp)
            });
            let part = c.sub(&base, &protected);
            c.because(part, r::DEDUCTION_PROTECTED_INCOME)
        };
        let v = self.after_taxes_t(&mut c, &base);
        Base::finish(c, &v)
    }

    /// `base` (a part of the income of Перелік № 146) after the taxes attributable to it.
    fn after_taxes_t(&self, c: &mut Calc, base: &Val) -> Val {
        let parts = self.taxes_t(c);
        let taxes = rules::taxes_sum_t(c, &parts);
        let taxable = self.taxable_t(c);
        rules::alimony_net_t(c, base, &taxes, &taxable)
    }
}

/// The address of a field in row `i` of the `taxes` table of the document.
pub(super) fn tax_field(i: usize, field: &str) -> Source {
    Source::field(format!("{T_TAXES}/{i}/{field}"))
}

/// An employee's accrued wages of the month (`accrued` of the `taxes` row plus the accruals of the
/// month's separate documents): an operand or their sum.
pub(super) fn accrued_t(c: &mut Calc, t: &EmployeeTaxes) -> Val {
    let i = t.row;
    let own = c.amount("accrued", t.accrued, || tax_field(i, "accrued"));
    if t.other_accrued.is_zero() {
        return own;
    }
    let other = c.amount("otherAccrued", t.other_accrued, || {
        tax_field(i, "otherAccrued")
    });
    c.add(&own, &other)
}

/// An employee's PDFO and military levy of the month (this document and the separate documents of
/// the month) as operands, the fields of the `taxes` row.
pub(super) fn taxes_t(c: &mut Calc, t: &EmployeeTaxes) -> Vec<Val> {
    let i = t.row;
    vec![
        c.amount("pdfo", t.pdfo, || tax_field(i, "pdfo")),
        c.amount("otherPdfo", t.other_pdfo, || tax_field(i, "otherPdfo")),
        c.amount("militaryLevy", t.military_levy, || {
            tax_field(i, "militaryLevy")
        }),
        c.amount("otherMilitaryLevy", t.other_military_levy, || {
            tax_field(i, "otherMilitaryLevy")
        }),
    ]
}

/// Whether an accrual row is in the alimony base (Перелік № 146): by the flag of the row, otherwise
/// of its kind; an income that exists only for taxes is not.
pub(super) fn in_alimony_base(kinds: &Kinds, r: &AccrualRow) -> bool {
    kinds
        .get(&r.kind)
        // saturate: a row without its own flag takes the flag of its accrual kind
        .is_some_and(|k| r.alimony_base.unwrap_or(k.alimony_base) && !k.tax_only)
}

/// The base of the limits of the monthly payroll for an employee, and its trace
/// (`payroll.deduction_base`). Under (а) it is the wages the payroll pays itself after the taxes:
/// the net of the month less the net of the salary of the first half of the month and of each
/// separate payment of the month (the vacation pay, the sums of a dismissal, the compensation of a
/// vacation, from their fields `accrued`, `pdfo`, `militaryLevy` of the table `taxes`), not less
/// than zero. `part` of the protected income of the month and of each separate payment
/// (`separate_protected`) is left out. Under (б) it is the net of the month
/// ([`rules::PAYROLL_LIMIT_BASE`]).
///
/// The wages of the month paid to the employee before the payroll beyond what the separate payments
/// of the month pay (`ahead`: the rows of the payments for the month on 661 before the payroll,
/// [`paid_ahead`]) are also a payment of wages: an advance entered by hand, without its own
/// accrual, so the payroll does not pay it again. A separate payment not paid yet keeps its whole
/// net in the base of the advance, so the advance is not overstated.
pub(super) fn payment_base(
    ex: Explain<'_>,
    wages: &impl Earnings,
    interim: &[InterimDoc],
    separate_protected: &[Protected],
    part: impl Fn(&Protected) -> Amount,
    ahead: &[SourceRow],
    net: &Base,
) -> Base {
    let EmployeeRows { emp, protected, .. } = *wages.rows();
    let protected = part(&protected);
    let separate_protected: Vec<Amount> = separate_protected.iter().map(part).collect();
    // The first half of the month is a separate payment of wages (ст. 115 КЗпП) made before the
    // payroll, so the payroll does not pay it again.
    let separate: Vec<(&InterimDoc, usize, &InterimTaxes, Amount)> = interim
        .iter()
        .zip(&separate_protected)
        .flat_map(|(d, protected)| {
            d.taxes
                .iter()
                .enumerate()
                .filter(|(_, x)| x.employee == emp)
                .map(move |(k, x)| (d, k, x, *protected))
        })
        .collect();
    let paid: Amount = ahead.iter().map(|a| a.amount).sum();
    let separate_to_pay: Amount = separate.iter().map(|(_, _, x, _)| x.to_pay).sum();
    let advance = (paid - separate_to_pay).max_of(Amount::ZERO);
    if rules::PAYROLL_LIMIT_BASE == rules::PayrollLimitBase::Month
        || (separate.is_empty() && advance.is_zero())
    {
        return net.clone();
    }
    let mut c = ex.calc();
    let month = if protected.is_zero() {
        let accrued = wages.accrued_t(&mut c);
        let taxes = wages.taxes_t(&mut c);
        rules::net_t(&mut c, &accrued, &taxes)
    } else {
        wages.levied_t(&mut c, protected)
    };
    let at = |d: &InterimDoc, k: usize, field: &'static str| {
        let doc = DocRef::new(d.id, d.doc_type.clone(), d.number.clone(), d.date);
        move || Source::document_field(doc.clone(), format!("{T_TAXES}/{k}/{field}"))
    };
    let v = if separate.is_empty() {
        month
    } else {
        let nets: Vec<Val> = separate
            .iter()
            .map(|(d, k, x, protected)| {
                let accrued = c.amount("separateAccrued", x.accrued, at(d, *k, "accrued"));
                let taxes = vec![
                    c.amount("separatePdfo", x.pdfo, at(d, *k, "pdfo")),
                    c.amount(
                        "separateMilitaryLevy",
                        x.military_levy,
                        at(d, *k, "militaryLevy"),
                    ),
                ];
                if protected.is_zero() {
                    return rules::net_t(&mut c, &accrued, &taxes);
                }
                let of = DocRef::new(d.id, d.doc_type.clone(), d.number.clone(), d.date);
                let protected = c.amount("separateProtected", *protected, || Source::document(of));
                let part = c.sub(&accrued, &protected);
                let taxes = rules::taxes_sum_t(&mut c, &taxes);
                let taxable = if x.pdfo_base.is_positive() && x.pdfo_base < x.accrued {
                    c.amount("separatePdfoBase", x.pdfo_base, at(d, *k, "pdfoBase"))
                } else {
                    accrued
                };
                rules::part_after_taxes_t(
                    &mut c,
                    &part,
                    &taxes,
                    &taxable,
                    r::DEDUCTION_PROTECTED_INCOME,
                )
            })
            .collect();
        let separate_v = sum_t(&mut c, &nets);
        c.sub(&month, &separate_v)
    };
    let v = if advance.is_zero() {
        v
    } else {
        // Collects the wages of the month paid ahead of the payroll without their own accrual.
        let paid_vals: Vec<Val> = ahead
            .iter()
            .map(|r| c.amount("paidAhead", r.amount, || r.field(T_PAYMENTS, "amount")))
            .collect();
        let paid_v = sum_t(&mut c, &paid_vals);
        let advance_v = if separate.is_empty() {
            paid_v
        } else {
            let to_pay: Vec<Val> = separate
                .iter()
                .map(|(d, k, x, _)| c.amount("separateToPay", x.to_pay, at(d, *k, "toPay")))
                .collect();
            let to_pay_v = sum_t(&mut c, &to_pay);
            let a = c.sub(&paid_v, &to_pay_v);
            non_negative_t(&mut c, &a)
        };
        let advance_v = c.because(advance_v, r::DEDUCTION_PAID_AHEAD);
        c.sub(&v, &advance_v)
    };
    let v = non_negative_t(&mut c, &v);
    let v = c.because(v, r::DEDUCTION_BASE_OF_PAYMENT);
    Base::finish(c, &v)
}

/// One value or the sum of several, in money.
pub(super) fn sum_t(c: &mut Calc, vals: &[Val]) -> Val {
    match vals {
        [one] => one.clone(),
        many => {
            let s = c.sum(many);
            c.as_unit(s, Unit::Money)
        }
    }
}

/// The rows of the wage payments for month `p` on 661 posted before the payroll `doc` (excluding
/// those entered on its basis), by employee: the wages of the month already paid
/// ([`payment_base`]).
pub(super) fn paid_ahead(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    p: Period,
) -> Result<HashMap<Id, Vec<SourceRow>>> {
    let mut out: HashMap<Id, Vec<SourceRow>> = HashMap::new();
    if ctx.app().document_meta(PAYMENT_DOC).is_none() {
        return Ok(out);
    }
    // The payments of the month `p` (the header field `period`) dated up to the document, by the
    // index of the accounting months.
    let bound = history_bound(doc);
    for pay_doc in crate::queries::page::posted_of_months(ctx, &doc.org, &[PAYMENT_DOC], p, p)?
        .into_iter()
        .filter(|d| d.date <= doc.date)
    {
        if pay_doc.id == doc.id
            || pay_doc.based_on == Some(doc.id)
            || !bound.includes(pay_doc.moment())
        {
            continue;
        }
        for (i, row) in pay_doc.rows(T_PAYMENTS).iter().enumerate() {
            let Some(emp) = pay::employee(row)? else {
                continue;
            };
            if pay::account(row)? != acc::WAGES.code() {
                continue;
            }
            let amount = pay::amount(row, PaymentLine::F.amount)?;
            if amount.is_zero() {
                continue;
            }
            out.entry(emp).or_default().push(SourceRow {
                doc: DocRef::new(
                    pay_doc.id,
                    PAYMENT_DOC,
                    pay_doc.number.clone(),
                    pay_doc.date,
                )
                .version(pay_doc.version),
                row: i,
                amount,
            });
        }
    }
    Ok(out)
}
