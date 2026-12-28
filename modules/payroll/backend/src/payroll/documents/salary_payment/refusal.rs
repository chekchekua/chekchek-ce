//! The check of «Заповнити» on a salary payment and its rejections: the declared cheap conditions
//! under which the form shows the command as unavailable and the core rejects it when pressed
//! ([`fill_check`]); the rejection that no cheap condition can predict ([`NOTHING_TO_PAY`], which
//! the fill returns when pressed); and the month before the start of accounting, whose salary is
//! the opening balance of 661.

use module_sdk_ledger::prelude::*;

use super::settlements::{first_halves_of, separate_accruals};
use super::{accruals_of, month_acts_filter, unchanged_rows};
use crate::payroll::calc::doc_period;

/// The organization's accounting start ([`module_sdk_ledger::closing::accounting_start`]) if month
/// `p` is before it. The salary of such a month is the opening balance ([`opening_due`]).
pub(super) fn start_after(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    p: Period,
) -> Result<Option<chrono::NaiveDate>> {
    Ok(module_sdk_ledger::closing::accounting_start(ctx, org)?
        .filter(|start| p.last_day() < *start))
}

/// Whether month `p` is before the start of accounting of the organization ([`start_after`]).
fn before_start(ctx: &dyn module_sdk_ledger::BoundedReads, org: &Id, p: Period) -> Result<bool> {
    Ok(start_after(ctx, org, p)?.is_some())
}

/// Whether «Заповнити» on a payment can run (its declared cheap check, `DocumentType::fill_check`):
/// the month is given, and by the date of the payment the month has a posted payroll, a separate
/// accrual (the first half of the month, a vacation, a dismissal) or an act, or it is before the
/// start of accounting (the salary is then the opening balance, [`opening_due`]). A payment dated
/// earlier than the accrual of its month is told so. Reads only the headers of the month's
/// documents. For a month with accruals, the command reports «Nothing left to pay» (from the
/// settlements) only when pressed ([`NOTHING_TO_PAY`]).
pub(super) fn fill_check(
    ctx: &dyn module_sdk_ledger::InteractiveReads,
    doc: &Document,
) -> Result<()> {
    let p = month_of(doc)?;
    let heads = |f| crate::queries::page::document_heads_whole(ctx, f);
    let accruals = heads(accruals_of(&doc.org, p))?;
    let accrued = accruals.iter().any(|a| a.date <= doc.date);
    if accrued || !heads(separate_accruals(ctx, doc, p, true))?.is_empty() {
        return Ok(());
    }
    if let Some(text) = before_accrual(doc, p, &accruals) {
        return Err(Error::business(text));
    }
    if !heads(month_acts_filter(doc, p))?.is_empty() || before_start(ctx, &doc.org, p)? {
        return Ok(());
    }

    let first_halves = heads(first_halves_of(&doc.org, p))?;
    match before_accrual(doc, p, &first_halves) {
        Some(text) => Err(Error::business(text)),
        None => Err(nothing_to_pay(doc, p, &accruals)?),
    }
}

/// The month of a payment. If it is blank, «Заповнити» is rejected.
pub(super) fn month_of(doc: &Document) -> Result<Period> {
    doc_period(doc)?.ok_or_else(|| Error::business(NO_MONTH))
}

/// The rejection kind of «Заповнити» for a month with nothing left to pay
/// (`DocumentType::fill_press_refusals`).
pub const NOTHING_TO_PAY: &str = "NOTHING_TO_PAY";

/// The error that rejects «Заповнити» for a month `p` with nothing to pay on the date of the
/// payment; `accruals` are the payrolls of the month: when they are all later, the rest of the
/// month is due only after them.
pub(super) fn nothing_to_pay(doc: &Document, p: Period, accruals: &[Document]) -> Result<Error> {
    let later = before_accrual(doc, p, accruals);
    crate::domain::refusal::refused(
        later.unwrap_or_else(|| format!(
            "За {} нічого виплачувати: немає проведеного нарахування зарплати з невиплаченими сумами (нараховане за місяць уже виплачено проведеними виплатами) і невиплачених актів за договорами ЦПХ{}",
            p.label_ua(),
            unchanged_rows(doc),
        )),
        NOTHING_TO_PAY,
    )
}

/// The error «Заповнити» returns when the month of the payment is missing.
const NO_MONTH: &str = "Заповніть «За місяць»";

/// The rejection message for a payment dated earlier than every payroll of its month `p`
/// (`accruals`), because the wages of a month are due only after they are accrued. `None` if the
/// payment is not dated that early.
pub(super) fn before_accrual(doc: &Document, p: Period, accruals: &[Document]) -> Option<String> {
    let late = accruals
        .iter()
        .filter(|a| a.date > doc.date)
        .min_by_key(|a| a.date)?;
    if !accruals.iter().all(|a| a.date > doc.date) {
        return None;
    }
    Some(format!(
        "Зарплату за {} нараховано документом {} від {}, а дата виплати {} — раніша: на цю дату зарплата за місяць ще не нарахована, і до виплати лише борги попередніх місяців. Поставте дату виплати не ранішою за {} і натисніть «Заповнити» ще раз{}",
        p.label_ua(),
        late.number,
        late.date.format("%d.%m.%Y"),
        doc.date.format("%d.%m.%Y"),
        late.date.format("%d.%m.%Y"),
        unchanged_rows(doc),
    ))
}
