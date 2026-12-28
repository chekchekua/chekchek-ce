//! What the documents and the step «Перевірка зарплати» say of the premiums of the medical
//! insurance ([`crate::payroll::documents::staff_insurance`]):
//!
//! * the payroll and the act that tax a part above the limit — how the limit is counted;
//! * a premium of the month that no posted document has taxed: its document came after the payroll
//!   or the act of the month, or the contractor has no act in it.

use std::collections::BTreeSet;

use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::domain::text::fmt_amount;
use crate::hr::{Employee, doc_types::DISMISSAL};
use crate::payroll::calc::{ACCRUAL_DOC, AccrualRow, T_ACCRUALS, accrual_rows};
use crate::payroll::documents::gph_act::GPH_ACT;
use crate::payroll::documents::staff_insurance::premium::{self, Premium, above_limit_text};
use crate::payroll::model::catalogs::accrual_kind::{ExemptRule, Kinds};
use crate::payroll::rules::notices::{PayrollClosingNotice, PayrollDocNotice};

/// The documents that tax a premium.
const TAXING: [&str; 3] = [ACCRUAL_DOC, DISMISSAL, GPH_ACT];

/// The payroll taxes a part of the premiums above the limit.
pub(crate) fn above_limit(kinds: &Kinds, rows: &[AccrualRow]) -> Option<Notice> {
    let is_premium = |r: &&AccrualRow| {
        kinds
            .get(&r.kind)
            .is_some_and(|k| k.exempt == Some(ExemptRule::Insurance))
    };
    let taxed: Amount = rows
        .iter()
        .filter(is_premium)
        .map(|r| r.amount - r.exempt)
        .sum();
    taxed.is_positive().then(|| {
        Notice::on(
            PayrollDocNotice::InsuranceAboveLimit,
            FieldError::new(T_ACCRUALS, above_limit_text(taxed)),
        )
    })
}

/// The premiums paid in month `p` that no posted document has taxed.
pub(crate) fn untaxed(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<Vec<Notice>> {
    let paid = premium::paid(ctx, org, (p.first_day(), p.last_day()))?;
    if paid.is_empty() {
        return Ok(Vec::new());
    }

    // The payroll of a later month takes the premium of a document that came after the payroll of
    // its own.
    let mut taxed = BTreeSet::new();
    for doc_type in TAXING {
        for doc in ctx.documents_of_period(org, doc_type, p.first_day(), dates::OPEN_END)? {
            let rows = accrual_rows(&doc, p)?;
            taxed.extend(
                rows.into_iter()
                    .filter_map(|r| Some((r.employee, r.source?))),
            );
        }
    }
    let mut out = Vec::new();
    for one in paid {
        if !taxed.contains(&(one.employee.id(), one.document.id)) {
            out.push(notice(ctx, &one)?);
        }
    }
    Ok(out)
}

fn notice(ctx: &ReadCtx<'_>, one: &Premium) -> Result<Notice> {
    let person = Employee::load(ctx, &one.employee.id())?;
    let action = if person.employment.is_contractor() {
        "Складіть акт цього місяця або перерахуйте й перепроведіть складений: податки з платежу утримує акт"
    } else {
        "Натисніть «Заповнити» в «Нарахуванні зарплати» цього місяця й перепроведіть його; якщо місяць уже подано у звітності — платіж візьме наступне нарахування"
    };
    let text = format!(
        "{}: страховий платіж {} грн («Страхування працівників» {} від {}) не потрапив ні в нарахування зарплати, ні в акт. {action}",
        person.name,
        fmt_amount(one.amount),
        one.document.number,
        module_sdk_ledger::kernel::format_date_ua(one.document.date),
    );
    Ok(
        Notice::new(PayrollClosingNotice::InsuranceNotTaxed, text).link(Link::Document {
            id: one.document.id,
        }),
    )
}
