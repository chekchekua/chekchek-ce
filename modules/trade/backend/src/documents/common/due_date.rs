//! «Оплатити до» (`dueDate`) of a document with a contract: blank means the document date plus the
//! payment days of the contract (`paymentDays`), and the print forms
//! ([`crate::print::common::due_date`]), the settlements and the limitation period read it that
//! way. The form shows that date under the blank field ([`due_date_state`]), so the accountant sees
//! what the program will use. The contract sets the term of the obligation: ЦК України ст. 530.
//!
//! A term of days that runs out on a day off ends on the next working day ([`term_end`], ЦКУ
//! ст. 254 ч. 5). A date typed in the document is a point in time, not a term (ст. 252 ч. 2), and
//! is not moved.

use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::core_catalogs::ContractData;
use module_sdk_ledger::field_states::FieldState;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

/// The header field of the payment term.
pub const DUE_DATE: &str = "dueDate";

/// The last day to pay a debt made on `from` with a term of `days` (`paymentDays` of the contract):
/// from a day off it moves to the next working day (ЦКУ ст. 253, 254 ч. 5). Without days there is no
/// term to end, and the debt is due on its own day (ст. 692 ч. 1). A date beyond the calendar stays
/// `Date::MAX`.
pub fn term_end(calendar: &NormCalendar, from: Date, days: i64) -> Date {
    if days <= 0 {
        return from;
    }
    let end = dates::add_days(from, days);
    if end == Date::MAX {
        return end;
    }
    calendar.next_working_day(end)
}

/// The date and the days by the contract of `doc`: the end of `paymentDays` from the document date
/// ([`term_end`]); `None` without a contract or a term.
pub fn contract_due_date(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<(chrono::NaiveDate, i64)>> {
    let Some(contract) = doc.header.read(super::TradeHeader::F.contract)? else {
        return Ok(None);
    };
    let days = ctx
        .catalog_item(&contract.id())?
        .data
        .read(ContractData::F.payment_days)?
        // saturate: a contract without a term of payment has no due date (zero days)
        .unwrap_or(0);
    if days <= 0 {
        return Ok(None);
    }
    let calendar = NormCalendar::load(ctx)?;
    Ok(Some((term_end(&calendar, doc.date, days), days)))
}

/// The state of a blank «Оплатити до»: its hint is the date by the contract («За договором — до
/// 03.12.2026 (строк оплати 30 дн.)»). Nothing if a date is typed in the field or there is no term.
pub fn due_date_state(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<(String, FieldState)>> {
    if doc.header.get_date(DUE_DATE)?.is_some() {
        return Ok(Vec::new());
    }
    let Some((date, days)) = contract_due_date(ctx, doc)? else {
        return Ok(Vec::new());
    };
    let moved = if date > dates::add_days(doc.date, days) {
        ", з вихідного — на робочий день"
    } else {
        ""
    };
    Ok(vec![(
        DUE_DATE.to_string(),
        FieldState::default().with_hint(format!(
            "За договором — до {} (строк оплати {days} дн.{moved})",
            module_sdk_ledger::kernel::format_date_ua(date)
        )),
    )])
}
