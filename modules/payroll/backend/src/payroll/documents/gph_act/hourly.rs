//! The fee of a gig specialist by the hour (Закон № 1667-IX, ч. 1 ст. 19: «залежно від … кількості
//! часу, витраченого на їх виконання»): the hours of the posted «Облік часу за об'єктами витрат» in the
//! period of the act × the rate of the contract. A gig specialist has no timesheet П-5, so that
//! document is the ground of the accrual.

use module_sdk_ledger::kernel::{Exact, Hours, Rounding};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Ref, TypedRow};

use super::compute::Works;
use super::{GphActHeader, WORKS, WorkLine, contract_data, contract_of};
use crate::hr::{labor_day, labor_rows};
use crate::payroll::model::catalogs::gph_contract::{GigFeeForm, GphContractData};
use crate::payroll::rules::notices::PayrollDocNotice;

type Card = <GphContractData as FieldSet>::Draft;

/// Whether the contract of the act pays by the hour.
pub(super) fn is_hourly(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    Ok(match contract_of(ctx, doc)? {
        Some(c) => contract_data(&c)?.fee_form == Some(GigFeeForm::Hourly),
        None => false,
    })
}

/// The hours of the period × the rate; `None` without the hours, the rate or the period.
pub(super) fn works(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    card: &Card,
) -> Result<Option<Works>> {
    let f = GphActHeader::F;
    let (Some(rate), Some(employee), Some(from), Some(to)) = (
        card.hour_rate,
        card.employee,
        doc.header.read(f.period_from)?,
        doc.header.read(f.period_to)?,
    ) else {
        return Ok(None);
    };
    let mut hours = Hours::ZERO;
    let mut period = Period::of(from);
    while period.first_day() <= to {
        for r in labor_rows(ctx, Ref::new(doc.org), period)? {
            let day = labor_day(r.day, period);
            if r.employee == employee && from <= day && day <= to {
                hours += r.hours;
            }
        }
        period = period.next();
    }
    if hours.is_zero() {
        return Ok(None);
    }
    let qty = Exact::new(hours.value());
    Ok(Some(Works {
        qty,
        unit: Some("год".into()),
        price: rate,
        amount: (qty * Exact::from(rate)).round(Rounding::Kopeck),
    }))
}

/// What an act without works is told: a contract by the hour takes them from the time record, so the
/// message names the period it found no hours in and the date of hours recorded without a day.
pub(super) fn no_works(card: Option<&Card>, from: Option<Date>, to: Option<Date>) -> String {
    match (card, from, to) {
        (Some(card), Some(from), Some(to)) if card.fee_form == Some(GigFeeForm::Hourly) => {
            use module_sdk_ledger::kernel::format_date_ua;
            format!(
                "Обліку часу виконавця за {}–{} немає. Проведіть «Облік часу за об'єктами витрат» \
                 або змініть період робіт: години без дня належать до останнього дня місяця",
                format_date_ua(from),
                format_date_ua(to)
            )
        }
        _ => "Додайте виконані роботи (послуги)".to_string(),
    }
}

/// The fee of the act differs from the hours × the rate: the hours changed after the act, or the
/// accountant entered another sum. It is a warning, because a contract may raise the fee for the
/// quality or the term of the works (ч. 2 ст. 19).
pub(super) fn notice(ctx: &dyn PostingReads, doc: &Document) -> Result<Option<Notice>> {
    let Some(contract) = contract_of(ctx, doc)? else {
        return Ok(None);
    };
    let card = contract_data(&contract)?;
    if card.fee_form != Some(GigFeeForm::Hourly) || doc.rows(WORKS.name()).is_empty() {
        return Ok(None);
    }
    let by_hours = works(ctx, doc, &card)?;
    let (hours, due) = match &by_hours {
        Some(w) => (w.qty, w.amount),
        None => (Exact::ZERO, Amount::ZERO),
    };
    let mut fee = Amount::ZERO;
    for row in doc.rows(WORKS.name()) {
        if let Some(amount) = row.read(WorkLine::F.amount)? {
            fee += amount;
        }
    }
    if fee == due {
        return Ok(None);
    }
    Ok(Some(Notice::on(
        PayrollDocNotice::GigHoursDiffer,
        FieldError::new(
            GphActHeader::F.amount.name(),
            format!(
                "Винагорода {} грн, а за обліком часу {} год × ставка гіг-контракту = {} грн",
                module_sdk_ledger::kernel::format_amount_ua(fee),
                hours.format_ua(),
                module_sdk_ledger::kernel::format_amount_ua(due),
            ),
        ),
    )))
}
