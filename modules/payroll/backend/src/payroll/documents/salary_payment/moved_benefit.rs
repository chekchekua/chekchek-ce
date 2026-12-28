//! The sick pay already paid with the wages of an earlier month whose accrual has moved to the
//! month of the decision ([`crate::payroll::calc::sick::accrual_month`]). The payment of the
//! earlier month stays above its accrual, and the month of the decision accrues the same sum: it is
//! not a debt of the employee and is not paid again.

use std::collections::BTreeSet;

use module_sdk_ledger::acc;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::settlements::{month_accruals, settlements_of_month};
use crate::domain::text::fmt_amount;
use crate::hr::absence_of;
use crate::payroll::calc::T_ACCRUALS;
use crate::payroll::calc::sick::accrual_month;
use crate::payroll::documents::payroll_accrual::model::AccrualLine;

/// The benefit of an employee accrued in the month of the payment and paid for earlier months.
#[derive(Default)]
pub(super) struct PaidEarlier {
    pub amount: Amount,
    /// The earlier months it was paid for, in order.
    months: Vec<Period>,
}

impl PaidEarlier {
    /// What the accountant does with the row of the payment, for the part `amount`.
    pub fn text(&self, amount: Amount) -> String {
        let months: Vec<String> = self.months.iter().map(|m| m.label_ua()).collect();
        let sum = fmt_amount(amount);
        format!(
            " {sum} грн — це лікарняні, які вже виплачено за {}, а тепер нараховано в місяці рішення про їх призначення. Удруге їх не виплачують: зменште рядок на {sum} грн, а якщо лишається 0,00 — приберіть його.",
            months.join(", "),
        )
    }
}

/// What the payments for the earlier months paid to `emp` on `account` above the accrual of those
/// months, when the payroll of `p` accrues sick leaves closed in them.
pub(super) fn paid_earlier(
    ctx: &dyn PostingReads,
    doc: &Document,
    (p, emp, account): (Period, Id, &str),
) -> Result<PaidEarlier> {
    let mut out = PaidEarlier::default();
    if account != acc::OTHER_EMPLOYEE_PAYMENTS.code() {
        return Ok(out);
    }

    let Some(first) = first_closed(ctx, doc, p, emp)? else {
        return Ok(out);
    };
    for month in first.through(p.prev()) {
        let accruals = month_accruals(ctx, &doc.org, month)?;
        if accruals.is_empty() {
            continue;
        }
        let over = settlements_of_month(ctx, doc, month, &accruals)?.paid_over_due(emp, account);
        if over.is_positive() {
            out.amount += over;
            out.months.push(month);
        }
    }
    Ok(out)
}

/// The earliest month the sick leaves of `emp` accrued by the payroll of `p`, the month of their
/// decision, are closed in; `None` without such a leaf closed before `p`.
fn first_closed(
    ctx: &dyn PostingReads,
    doc: &Document,
    p: Period,
    emp: Id,
) -> Result<Option<Period>> {
    let f = AccrualLine::F;
    let mut sources = BTreeSet::new();
    for payroll in month_accruals(ctx, &doc.org, p)? {
        for row in payroll.rows(T_ACCRUALS) {
            if row.read(f.employee)?.is_some_and(|e| e.id() == emp)
                && let Some(source) = row.read(f.source_doc)?
            {
                sources.insert(source.id());
            }
        }
    }

    let mut closed: BTreeSet<Period> = BTreeSet::new();
    for source in sources {
        let Some(leave) = absence_of(&ctx.document(&source)?)? else {
            continue;
        };
        let closed_in = Period::of(leave.to);
        if leave.is_sick()
            && !leave.is_at_work()
            && closed_in < p
            && accrual_month(ctx, &doc.org, &leave)? == p
        {
            closed.insert(closed_in);
        }
    }
    Ok(closed.first().copied())
}
