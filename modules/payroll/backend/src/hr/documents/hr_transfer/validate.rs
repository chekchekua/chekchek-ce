//! Additional rules of the transfer order (КЗпП у ред. від 23.10.2026,
//! zakon.rada.gov.ua/laws/show/322-08). ст. 32 ч. 3: a notice of 2 months before a change of
//! essential conditions; under martial law, not later than the day the conditions are introduced
//! (ч. 2 ст. 3 Закону № 2136-IX), and a transfer without consent only on the grounds of ч. 1 ст. 3
//! of that law. ст. 33 ч. 2: a transfer without consent for up to one month.

use crate::hr::rules::notices::HrDocNotice as N;
use chrono::Months;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use module_sdk_ledger::typed::{AnyDocRef, DocDraft, TypedRow};

use super::{HrTransfer, HrTransferHeader, TransferKind};
use crate::domain::text::fmt_date;
use crate::hr::documents::common::TermsFields;
use crate::hr::model::calendar::Calendar;
use crate::hr::model::catalogs::employee::{Employee, vacation_right_rows};
use crate::hr::model::norms::keys;
use crate::hr::queries::employment::{Terms, Timeline};

/// Errors of a transfer order (a part of its invariants, `impl DocInvariants for HrTransfer`).
pub fn validate_transfer(
    ctx: &dyn module_sdk_ledger::PostingReads,
    doc: &DocDraft<HrTransfer>,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let (f, h) = (HrTransferHeader::F, &doc.header);
    let from = h.effective_date;
    let kind = TransferKind::or_default(h.kind);
    if kind == TransferKind::Temp {
        match (h.end_date, from) {
            (None, _) => errors.push(
                f.end_date
                    .error("Для тимчасового переведення вкажіть, по яку дату воно діє"),
            ),
            (Some(e), Some(s)) if e < s => errors.push(
                f.end_date
                    .error("Дата закінчення тимчасового переведення раніша за дату початку"),
            ),
            (Some(_), _) => {}
        }
    }
    if kind.changes_work()
        && let Some(s) = from
    {
        crate::hr::queries::staffing::control(ctx, &doc.doc, s, h.employee, Some(errors), None)?;
    }
    Ok(())
}

/// A change of the expense account alone takes no personnel order, so it names the account and
/// leaves the terms of work as they are: a changed one needs an order of another kind.
pub fn validate_expense_only(
    doc: &DocDraft<HrTransfer>,
    in_force: &Terms,
    errors: &mut Vec<FieldError>,
) {
    let (f, h, terms) = (HrTransferHeader::F, &doc.header, TermsFields::F);
    if TransferKind::or_default(h.kind) != TransferKind::ExpenseAccount {
        return;
    }
    if h.expense.is_none() {
        errors.push(
            f.expense
                .error("Вкажіть рахунок, на який іде зарплата з дати «Діє з»"),
        );
    }

    let t = &h.terms;
    let differs = |new: Option<Id>, old: Option<Id>| new.is_some() && new != old;
    let changed = [
        (
            terms.division.name(),
            differs(t.division.map(|r| r.id()), in_force.division),
        ),
        (
            terms.position.name(),
            differs(t.position.map(|r| r.id()), in_force.position),
        ),
        (
            f.work_schedule.name(),
            differs(h.work_schedule.map(|r| r.id()), in_force.schedule),
        ),
        (
            terms.salary.name(),
            t.salary.is_some_and(|s| s != in_force.salary),
        ),
        (
            terms.work_rate.name(),
            t.work_rate.is_some_and(|r| r != in_force.rate),
        ),
    ];
    for (field, _) in changed.into_iter().filter(|(_, changed)| *changed) {
        errors.push(FieldError::new(
            field,
            "Умови праці змінює кадровий наказ: поверніть чинне значення або оберіть інший вид переведення",
        ));
    }
}

/// Warnings of a transfer order.
pub fn transfer_warnings(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<Notice>> {
    let f = HrTransferHeader::F;
    let mut out = Vec::new();
    let Some(from) = doc.header.read(f.effective_date)? else {
        return Ok(out);
    };
    let cal = Calendar::load(ctx)?;
    let martial = cal.is_martial(from);

    // From the day the Law came into force, while martial law lasts, ч. 1, 2 ст. 3 Закону № 2136-IX
    // switch off the one-month limit of ч. 2 ст. 33 and the notice of ч. 3 ст. 32 КЗпП.
    let transfer_unlimited = martial && keys::TEMP_TRANSFER_LIMIT_SUSPENDED.in_force(ctx, from)?;

    // The notice follows ч. 3 ст. 32 КЗпП and the redactions of ч. 2 ст. 3 Закону № 2136-IX (the
    // norm `hr.working_conditions_notice`): it is not applied 24.03–18.07.2022, and from 19.07.2022
    // it is given «не пізніш як до запровадження», while martial law lasts.
    let notice_rule = keys::working_conditions_notice(ctx, &cal, from)?;
    let notice_suspended = notice_rule != keys::WorkingConditionsNotice::TwoMonths;
    let kind = TransferKind::or_default(doc.header.read(f.kind)?);
    let consent = doc.header.read(f.consent)?.is_some_and(|b| b);
    match kind {
        // ч. 2 ст. 33 КЗпП: in peacetime, a temporary transfer without consent lasts up to one
        // month.
        TransferKind::Temp if !transfer_unlimited => {
            if let Some(end) = doc.header.read(f.end_date)?
                && !consent
                && end >= from + Months::new(keys::TEMP_TRANSFER_NO_CONSENT_MAX_MONTHS.on(ctx, from)?)
            {
                out.push(Notice::on(N::TransferTempMonth, FieldError::new(
                    f.end_date.name(),
                    "Тимчасове переведення без згоди працівника — на строк до одного місяця (ч. 2 ст. 33 КЗпП)",
                )));
            }
        }
        // ч. 1 ст. 3 Закону № 2136-IX: under martial law a transfer without consent, temporary or
        // not, has no one-month limit, but is allowed only to prevent or eliminate the consequences
        // of hostilities, with pay not below the average of the previous work. The warning is the
        // same as for a transfer.
        TransferKind::Transfer | TransferKind::Temp if !consent && transfer_unlimited => out.push(Notice::on(N::TransferMartialNoConsent, FieldError::new(
            f.consent.name(),
            "Під час воєнного стану переведення без згоди працівника допускається лише для відвернення або ліквідації наслідків бойових дій та інших обставин, що загрожують життю чи нормальним життєвим умовам людей, з оплатою не нижче середньої заробітної плати за попередньою роботою (ч. 1 ст. 3 Закону № 2136-IX); строк тимчасового переведення місяцем не обмежено. Інакше позначте згоду працівника",
        ))),
        TransferKind::Conditions if !notice_suspended => {
            let notice = doc.header.read(f.notice_date)?;
            let by = from - Months::new(keys::ESSENTIAL_CONDITIONS_NOTICE_MONTHS.on(ctx, from)?);
            if notice.is_none_or(|n| n > by) {
                out.push(Notice::on(N::TransferConditionsNotice, FieldError::new(
                    f.notice_date.name(),
                    format!(
                        "Про зміну істотних умов праці повідомляють не пізніше ніж за два місяці: до {} (ч. 3 ст. 32 КЗпП)",
                        fmt_date(by)
                    ),
                )));
            }
        }
        // ч. 2 ст. 3 Закону № 2136-IX (ред. № 2352-IX): under martial law the notice of a change of
        // essential conditions (ч. 3 ст. 32 КЗпП) is given «не пізніш як до запровадження таких
        // умов».
        TransferKind::Conditions
            if notice_rule == keys::WorkingConditionsNotice::BeforeIntroduction =>
        {
            let notice = doc.header.read(f.notice_date)?;
            if notice.is_none_or(|n| n > from) {
                out.push(Notice::on(N::TransferConditionsNotice, FieldError::new(
                    f.notice_date.name(),
                    format!(
                        "Під час воєнного стану про зміну істотних умов праці повідомляють не пізніше дня їх запровадження: до {} включно (ч. 2 ст. 3 Закону № 2136-IX)",
                        fmt_date(from)
                    ),
                )));
            }
        }
        TransferKind::Transfer if !consent && !transfer_unlimited => out.push(Notice::on(N::TransferNoConsent, FieldError::new(
            f.consent.name(),
            "Переведення на іншу роботу — лише за згодою працівника (ч. 1 ст. 32 КЗпП)",
        ))),
        // Nothing to warn about: with consent, a temporary transfer in peacetime within a month, a
        // move or a change of the salary, a change of the conditions while the notice is not
        // applied (ч. 2 ст. 3 Закону № 2136-IX, the first redaction).
        TransferKind::Conditions
        | TransferKind::Transfer
        | TransferKind::Temp
        | TransferKind::Move
        | TransferKind::SalaryChange
        | TransferKind::ExpenseAccount => {}
    }

    Ok(out)
}

/// The additional vacations of ст. 7, 8 Закону «Про відпустки» depend on the work: their length is
/// set by the time the employee is busy in those conditions (ч. 2 ст. 7, ч. 2 ст. 8), and only that
/// work counts towards them (ч. 2 ст. 9). A transfer to another position does not end the right of
/// the card, so a right in force without its last day goes on being accrued. The program does not
/// know whether the new position gives it too: the accountant decides.
pub fn additional_leave_warning(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Notice>> {
    let f = HrTransferHeader::F;
    let (Some(from), Some(employee)) = (
        doc.header.read(f.effective_date)?,
        doc.header.read(f.employee)?,
    ) else {
        return Ok(None);
    };
    if !TransferKind::or_default(doc.header.read(f.kind)?).changes_work() {
        return Ok(None);
    }
    let Some(card) = ctx.catalog_item_opt(&employee.id())? else {
        return Ok(None);
    };
    let rights: Vec<String> = vacation_right_rows(&card)?
        .into_iter()
        .filter(|r| r.to.is_none() && r.from.is_none_or(|d| d < from))
        .filter_map(|r| r.kind.filter(|k| k.is_alternative_ground()))
        .map(|k| format!("«{}»", k.label()))
        .collect();
    if rights.is_empty() {
        return Ok(None);
    }

    let emp = Employee::from_item(&card)?;
    let before = Timeline::load_excluding(ctx, &doc.org, &emp, Some(AnyDocRef(doc.id)))?;
    let old = before.terms_on(from).and_then(|t| t.into_value().position);
    let new = doc.header.read(TermsFields::F.position)?.map(|p| p.id());
    if old == new {
        return Ok(None);
    }
    Ok(Some(Notice::on(
        N::TransferAdditionalLeave,
        FieldError::new(
            TermsFields::F.position.name(),
            format!(
                "У картці працівника є право на додаткову відпустку без дати «По»: {}. Воно залежить від роботи на посаді (ч. 2 ст. 7, ч. 2 ст. 8, ч. 2 ст. 9 Закону «Про відпустки»), а переведення його не припиняє. Якщо нова посада такого права не дає, вкажіть у картці «По» — {}: інакше дні й далі нараховуватимуться",
                rights.join(", "),
                fmt_date(from - chrono::Days::new(1)),
            ),
        ),
    )))
}

/// Staff schedule warnings for a transfer that changes the work. The occupancy of the position
/// reads other orders, so these are warnings of the posting, not of the form.
pub fn transfer_staffing_warnings(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Notice>> {
    let f = HrTransferHeader::F;
    let mut out = Vec::new();
    let Some(from) = doc.header.read(f.effective_date)? else {
        return Ok(out);
    };
    let kind = TransferKind::or_default(doc.header.read(f.kind)?);
    let mut ignore = Vec::new();
    if kind.changes_work() {
        crate::hr::queries::staffing::control(
            ctx,
            doc,
            from,
            doc.header.read(f.employee)?,
            Some(&mut ignore),
            Some(&mut out),
        )?;
    }
    Ok(out)
}
