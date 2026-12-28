//! The notice about the benefit of a sick leave a payroll accrued before the month of the decision
//! on it ([`crate::payroll::calc::sick::accrual_month`]). The date of the decision is usually
//! entered after the payroll of the month the leaf is closed in; the program does not move a posted
//! sum by itself, the accountant calculates the payroll of both months again.

use chrono::NaiveDate;
use module_sdk_ledger::closing::recorded_closed_months;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::vat::locked_pending::lock_date;
use module_sdk_ledger::xml::filing::filed_day;

use crate::domain::text::{fmt_amount, fmt_date};
use crate::hr::{Absence, Absences, Employee, absence_of};
use crate::payroll::calc::sick::accrual_month;
use crate::payroll::calc::{ACCRUAL_DOC, T_ACCRUALS, doc_period};
use crate::payroll::documents::payroll_accrual::model::AccrualLine;
use crate::payroll::documents::sick_leave::SickLeaveHeader;
use crate::payroll::rules::notices::PayrollDocNotice as N;

/// The returns of a legal entity that show the income and the contributions of a month.
const MONTHLY_RETURNS: &[&str] = &["J0500111", "J0500110"];

/// The return of an individual entrepreneur: one for the three months of a quarter.
const QUARTERLY_RETURNS: &[&str] = &["F0500111"];

/// The benefit of a leaf in the payroll of a month before the month of the decision.
struct EarlyBenefit {
    leave: Id,
    from: NaiveDate,
    to: NaiveDate,
    assigned: NaiveDate,
    /// The month of the payroll that accrued it.
    accrued_in: Period,
    amount: Amount,
    /// The month is closed, locked or reported: its payroll is not calculated again.
    is_fixed: bool,
}

impl EarlyBenefit {
    fn text(&self) -> String {
        let (accrued_in, decided_in) = (
            self.accrued_in.label_ua(),
            Period::of(self.assigned).label_ua(),
        );
        let what = format!(
            "Допомогу {} грн за листком {}–{} нараховано в зарплаті за {accrued_in}, а призначено {}: дохід, податки і ЄСВ належать місяцю рішення",
            fmt_amount(self.amount),
            fmt_date(self.from),
            fmt_date(self.to),
            fmt_date(self.assigned),
        );
        let advice = if self.is_fixed {
            "Місяць уже закрито або Податковий розрахунок за нього подано, тож допомога лишається в ньому і вдруге не нараховується. Звірте дату рішення; якщо вона правильна, чи подавати уточнюючий розрахунок (ст. 50 ПКУ), вирішує бухгалтер".to_string()
        } else {
            format!(
                "Розрахуйте ще раз зарплату за {accrued_in}, потім за {decided_in} — допомога перейде в місяць рішення. Якщо її вже виплачено за {accrued_in}, у виплаті за {decided_in} зменште рядок рахунку 663 на виплачену суму (якщо лишається 0,00 — приберіть його): удруге її не виплачують"
            )
        };
        format!("{what}. {advice}")
    }
}

/// The benefits of `leave` accrued before the month of its decision, by the month of the payroll.
fn early_benefits(ctx: &dyn PostingReads, org: &Id, leave: &Absence) -> Result<Vec<EarlyBenefit>> {
    let closed_in = Period::of(leave.to);
    let decided_in = accrual_month(ctx, org, leave)?;
    let Some(assigned) = leave.assigned.filter(|_| decided_in > closed_in) else {
        return Ok(Vec::new());
    };

    let mut out: Vec<EarlyBenefit> = Vec::new();
    let payrolls =
        ctx.posted_document_heads_of_period(org, &[ACCRUAL_DOC], closed_in, decided_in.prev())?;
    for head in payrolls {
        let Some(accrued_in) = doc_period(&head)? else {
            continue;
        };
        let mut amount = Amount::ZERO;
        for row in ctx.document(&head.id)?.rows(T_ACCRUALS) {
            let f = AccrualLine::F;
            if row.read(f.source_doc)?.is_some_and(|d| d.id() == leave.doc)
                && let Some(sum) = row.read(f.amount)?
            {
                amount += sum;
            }
        }
        if amount.is_positive() {
            out.push(EarlyBenefit {
                leave: leave.doc,
                from: leave.from,
                to: leave.to,
                assigned,
                accrued_in,
                amount,
                is_fixed: is_fixed(ctx, org, accrued_in)?,
            });
        }
    }
    Ok(out)
}

/// The payroll of month `p` is not calculated again: the month is closed, locked or reported.
fn is_fixed(ctx: &dyn PostingReads, org: &Id, p: Period) -> Result<bool> {
    Ok(lock_date(ctx, org)?.is_some_and(|day| p.last_day() <= day)
        || recorded_closed_months(ctx, org)?.contains(&p)
        || filed_day(ctx, org, MONTHLY_RETURNS, p)?.is_some()
        || filed_day(ctx, org, QUARTERLY_RETURNS, p.quarter_end())?.is_some())
}

/// The notices of the posting of the sick leave `doc`.
pub(crate) fn document_notices(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Notice>> {
    let Some(leave) = absence_of(doc)?.filter(|a| !a.is_at_work()) else {
        return Ok(Vec::new());
    };
    let field = SickLeaveHeader::F.commission_date.name();
    Ok(early_benefits(ctx, &doc.org, &leave)?
        .iter()
        .map(|b| {
            Notice::on(
                N::BenefitAccruedBeforeDecision,
                FieldError::new(field, b.text()),
            )
        })
        .collect())
}

/// The notices of the closing of month `p`: from the month of the payroll that accrued the benefit
/// through the month of the decision.
pub(crate) fn closing_notices(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<Vec<Notice>> {
    let absences = Absences::load(ctx, org, None)?;
    let mut out = Vec::new();
    for emp in Employee::list(ctx, org)? {
        for leave in absences.of(&emp.id).filter(|a| a.is_sick()) {
            if Period::of(leave.to) > p || leave.assigned.is_none_or(|d| Period::of(d) < p) {
                continue;
            }
            for b in early_benefits(ctx, org, leave)? {
                if b.accrued_in <= p {
                    out.push(
                        Notice::new(
                            N::BenefitAccruedBeforeDecision,
                            format!("{}: {}", emp.name, b.text()),
                        )
                        .link(Link::Document { id: b.leave }),
                    );
                }
            }
        }
    }
    Ok(out)
}
