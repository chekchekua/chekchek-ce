//! Deductions from wages: the document `payroll.deduction_order` («Утримання з працівника») and
//! their calculation in the monthly payroll.
//!
//! * Bases: the net of the month (accrued − PDFO − military levy, ст. 70 Закону № 1404-VIII:
//!   deductions are taken from the wages after taxes); the alimony base is the income of the kinds
//!   of Перелік № 146 (`alimonyBase`) minus the taxes attributable to it.
//! * Alimony as a share (ст. 183 СК) or as a fixed sum (ст. 184 СК) is not less than the guaranteed
//!   minimum of 50 % of the subsistence minimum for a child of the respective age (абз. 2 ч. 2
//!   ст. 182 СК; the subsistence minimum comes from ст. 7 of the budget law) when the court
//!   decision says so.
//! * The order and the limits are in [`crate::payroll::domain::rules::limit_deductions`] (ст. 128
//!   КЗпП; ст. 70 Закону № 1404-VIII): 70 % of the net with alimony, otherwise 50 %; current
//!   alimony first, then arrears, then other writs, then deductions by the employer's order
//!   (ст. 127 КЗпП, ≤ 20 %); voluntary deductions (trade union dues, loans) without a limit. The
//!   shares are the parameters `deduction_limit_*` on the last day of the month
//!   ([`crate::payroll::model::rates::deduction_limits`]).
//! * What does not fit is carried to the next months: register `payroll.deductions` (due and
//!   withheld by order); the remaining debt of an arrears, a loan or a damage is the total minus
//!   everything withheld before.
//!
//! The calculation builder ([`module_sdk_ledger::kernel::trace::Calc`]; rules
//! `payroll.deduction_base`,
//! `payroll.alimony`, `payroll.union_dues`, `payroll.deduction_limits` of
//! [`crate::payroll::explain::deductions`]) computes the base, the amount due and the amount
//! withheld of each line: the same arithmetic gives the number of the line and, while a save
//! records, its trace (the net after the taxes, the share and the guaranteed minimum of the
//! children, the limit that cut the claim and what is carried to the next month).
//!
//! Postings of the monthly payroll: Dt 661 — Ct 685 (alimony, writs, trade union dues; the
//! recipient as the counterparty), Ct 377 (loan repayment; the employee as the counterparty), Ct
//! 372 (unspent travel advance, ст. 127 КЗпП; minus on the register `accountable` of the employee),
//! Ct 375 (damage, ст. 136 КЗпП).

use module_sdk_ledger::kernel::trace::Trace;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Link;
use module_sdk_ledger::typed::{Account, Ref, TypedRow};

use crate::payroll::documents::deduction_order::DeductionKind;
use crate::payroll::documents::payroll_accrual::model::DeductionLineRow;

mod alimony;
mod base;
mod due;
mod from_date;
mod interim;
mod limits;
mod month;
mod orders;
mod part_month;
mod post;
pub(crate) mod protected;
mod traces;
use due::LineDue;
pub use due::{per_payment, per_payment_sum};
pub use interim::compute_interim;
pub(crate) use interim::compute_interim_by;
pub use limits::{ALIMONY_LIMIT, DAMAGE_LIMIT, GENERAL_LIMIT, WRITS_LIMIT};
pub use month::{PayrollMonth, compute};
pub use orders::{DeductionOrder, ExecutorDebt, active_orders};
pub use post::{post, post_interim};
pub use traces::{put_interim_total_traces, put_traces};

/// A deduction of the month in the payroll document (table `deductions`).
#[derive(Debug, Clone, PartialEq)]
pub struct DeductionLine {
    pub employee: Id,
    pub order: Id,
    pub kind: DeductionKind,
    pub recipient: Option<Id>,
    pub contract: Option<Id>,
    pub account: Account,
    /// Base of the calculation (net or alimony base, accrued wages for trade union dues).
    pub base: Amount,
    /// Due for the month (without the carried shortfall).
    pub due: Amount,
    /// Shortfall of previous months carried to this one.
    pub carried: Amount,
    /// What the separate payments of the month withheld under the order (the monthly
    /// payroll's line only); `withheld` is the rest of the month's amount.
    pub interim_withheld: Amount,
    pub withheld: Amount,
    /// Remaining debt after this month (debt kinds) or shortfall carried further.
    pub remaining: Amount,
    pub note: String,
    /// Traces of the line's fields (`base`, `due`, `withheld`) while recording is on
    /// ([`put_traces`]); not part of the row.
    pub traces: Vec<(&'static str, Trace)>,
}

impl DeductionLine {
    /// The deduction of a line within the limits: `due` and `withheld`, without the amounts only
    /// the monthly payroll shows (`carried`, `interim_withheld`, `remaining`), the note and the
    /// traces.
    fn new(line: &LineDue<'_>, due: Amount, withheld: Amount) -> Self {
        let o = line.order;
        DeductionLine {
            employee: o.employee,
            order: o.id,
            kind: o.kind,
            recipient: o.recipient,
            contract: o.contract,
            account: o.kind.account().account(),
            base: line.base.amount,
            due,
            carried: Amount::ZERO,
            interim_withheld: Amount::ZERO,
            withheld,
            remaining: Amount::ZERO,
            note: String::new(),
            traces: Vec::new(),
        }
    }

    /// The row of the table `deductions` (a fresh row, as the payroll always wrote it).
    pub fn to_row(&self) -> Row {
        let f = DeductionLineRow::F;
        let mut r = Row::new();
        r.write(f.employee, Ref::new(self.employee));
        r.write(f.order, Link::new(self.order));
        r.write(f.kind, self.kind);
        r.write_opt(f.recipient, self.recipient.map(Ref::new));
        r.write_opt(f.contract, self.contract.map(Ref::new));
        r.write(f.account, self.account.clone());
        r.write(f.base, self.base);
        r.write(f.due, self.due);
        if !self.carried.is_zero() {
            r.write(f.carried, self.carried);
        }
        if !self.interim_withheld.is_zero() {
            r.write(f.interim_withheld, self.interim_withheld);
        }
        r.write(f.withheld, self.withheld);
        if !self.remaining.is_zero() {
            r.write(f.remaining, self.remaining);
        }
        if !self.note.is_empty() {
            r.write(f.note, self.note.clone());
        }
        r
    }

    /// The line of a stored row; `None` for an incomplete row (no employee or no order); a blank
    /// kind or account and a damaged value give an error naming the field.
    pub fn from_row(r: &Row) -> Result<Option<Self>> {
        let f = DeductionLineRow::F;
        let (Some(employee), Some(order)) = (r.read(f.employee)?, r.read(f.order)?) else {
            return Ok(None);
        };
        Ok(Some(DeductionLine {
            employee: employee.id(),
            order: order.id(),
            // The kind decides the limit and the account of the entry, so a row without one has no
            // default.
            kind: r.read_req(f.kind)?,
            recipient: r.read(f.recipient)?.map(|c| c.id()),
            contract: r.read(f.contract)?.map(|c| c.id()),
            account: r.read_req(f.account)?,
            base: r.read_or_default(f.base)?,
            due: r.read_or_default(f.due)?,
            carried: r.read_or_default(f.carried)?,
            interim_withheld: r.read_or_default(f.interim_withheld)?,
            withheld: r.read_or_default(f.withheld)?,
            remaining: r.read_or_default(f.remaining)?,
            note: r.read_or_default(f.note)?,
            traces: Vec::new(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kind of a stored row decides its limit and the account of its entry: a row without one,
    /// or without the account, is an error and not a voluntary deduction to 685.
    #[test]
    fn a_row_without_its_kind_or_account_is_an_error() {
        let f = DeductionLineRow::F;
        let mut row = Row::new();
        row.write(f.employee, Ref::new(Id::new()));
        row.write(f.order, module_sdk_ledger::typed::Link::new(Id::new()));
        row.write(f.withheld, Amount::from_int(100));
        let error = DeductionLine::from_row(&row).unwrap_err().to_string();
        assert!(error.contains("Вид утримання"), "{error}");

        row.write(f.kind, DeductionKind::Writ);
        let error = DeductionLine::from_row(&row).unwrap_err().to_string();
        assert!(error.contains("Рахунок"), "{error}");

        row.write(f.account, DeductionKind::Writ.account().account());
        let line = DeductionLine::from_row(&row).unwrap().unwrap();
        assert_eq!(line.account.code(), "685");
    }
}
