//! The split of a shift by the days of its checks (the table «Розбивка за днями чеків»).

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::{GrossAmount, format_amount_ua, format_date_ua};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::DocDraft;

use super::parse_datetime;
use super::rows::rows;
use crate::documents::common::{path, row_msg};
use crate::documents::retail_sales_report::lines::{Payments, day_payments};
use crate::documents::retail_sales_report::meta::{
    DAYS_LABEL, DayLine, DayLineDraft, Pay, RetailSalesReport, ZLineBase, ZReportHeader,
    ZReportTables,
};

/// Checks the split of a shift by the days of its checks (ПКУ п. 187.1 «б», п. 201.4): a shift that
/// crosses a month end must be split (an error otherwise, since the liabilities for the checks of
/// the month's last day belong to that month); the days are unique and lie between the day the
/// shift opened (the day before the Z-report if that is not given) and the date of the Z-report;
/// their totals add up to the header totals by forms of payment; a day's rows add up to that day's
/// totals; each row's check date is one of the days (or the date of the Z-report in a report
/// without the split).
pub(super) fn check(
    draft: &DocDraft<RetailSalesReport>,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    if draft.tables.check_days.is_empty() {
        check_unsplit(draft, errors);
        return Ok(());
    }
    let days = check_day_rows(draft, errors);
    let by_day = day_payments(&draft.doc)?;
    check_header_totals(&draft.doc, &by_day, errors)?;
    check_rows_of_days(draft, &days, &by_day, errors);
    Ok(())
}

/// The day of a moment of the shift, `None` when it is blank or not a time (another check refuses
/// that).
fn day_of(time: &Option<String>) -> Option<Date> {
    time.as_deref().and_then(parse_datetime).map(|t| t.date())
}

/// A report without the split: the shift lies within one month, and all the checks are of the day
/// of the report.
fn check_unsplit(draft: &DocDraft<RetailSalesReport>, errors: &mut Vec<FieldError>) {
    let header = &draft.header;
    if let (Some(opened), Some(closed)) = (
        day_of(&header.shift_opened_at),
        day_of(&header.shift_closed_at),
    ) && Period::of(opened) != Period::of(closed)
    {
        errors.push(FieldError::new(
            ZReportHeader::F.shift_opened_at.name(),
            format!(
                "Зміна перетинає межу місяця ({} — {}): податкові зобов'язання й ПН за щоденними підсумками виникають у день продажу незалежно від дати Z-звіту (п. 187.1 «б», п. 201.4 ПКУ), тож виручка й ПДВ чеків {} належать до періоду «{}». Заповніть «{DAYS_LABEL}» (якщо всі чеки зміни — одного дня, один рядок з цією датою) і дату чеків у рядках",
                format_date_ua(opened),
                format_date_ua(closed),
                format_date_ua(opened),
                Period::of(opened).label_ua()
            ),
        ));
    }

    for row in rows(draft) {
        if let Some(day) = row.base.check_date
            && day != draft.doc.date
        {
            errors.push(row.error(
                ZLineBase::F.check_date,
                &format!(
                    "дата чеків {} відрізняється від дати Z-звіту: заповніть «{DAYS_LABEL}»",
                    format_date_ua(day)
                ),
            ));
        }
    }
}

/// The rows of the split by themselves. Returns their days.
fn check_day_rows(draft: &DocDraft<RetailSalesReport>, errors: &mut Vec<FieldError>) -> Vec<Date> {
    let (table, f) = (ZReportTables::F.check_days, DayLine::F);
    let last = draft.doc.date;
    let first = match day_of(&draft.header.shift_opened_at) {
        Some(day) => day,
        // saturate: the first day of the calendar has no day before it
        None => last.pred_opt().unwrap_or(last),
    };
    let mut days: Vec<Date> = Vec::new();
    for (i, row) in draft.tables.check_days.iter().enumerate() {
        let mut refuse = |field: &str, message: &str| {
            errors.push(FieldError::new(
                path(table, i, field),
                row_msg(DAYS_LABEL, i, message),
            ));
        };
        let Some(day) = row.date else {
            refuse(f.date.name(), "не заповнено день чеків");
            continue;
        };
        if days.contains(&day) {
            refuse(
                f.date.name(),
                &format!("день {} уже є в розбивці", format_date_ua(day)),
            );
        }
        days.push(day);
        if day > last || day < first {
            refuse(
                f.date.name(),
                &format!(
                    "день чеків {} поза зміною: від {} до дати Z-звіту {}",
                    format_date_ua(day),
                    format_date_ua(first),
                    format_date_ua(last)
                ),
            );
        }
        for field in negative_sums(row) {
            refuse(field, "сума не може бути від'ємною");
        }
    }
    days
}

/// The fields of a row of the split with a negative sum.
fn negative_sums(row: &DayLineDraft) -> Vec<&'static str> {
    let f = DayLine::F;
    [
        (f.sales_cash, row.sales_cash),
        (f.sales_card, row.sales_card),
        (f.sales_other, row.sales_other),
        (f.returns_cash, row.returns_cash),
        (f.returns_card, row.returns_card),
        (f.returns_other, row.returns_other),
    ]
    .into_iter()
    .filter(|(_, amount)| amount.is_some_and(|a| a.is_negative()))
    .map(|(field, _)| field.name())
    .collect()
}

/// One of the sums of the payments.
type SumOf = fn(&Payments) -> Amount;

/// The days add up to the totals of the header, form by form.
fn check_header_totals(
    doc: &Document,
    by_day: &BTreeMap<Date, Payments>,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let hf = ZReportHeader::F;
    let header = Payments::of(doc)?;
    let totals: [(_, SumOf); 8] = [
        (hf.sales_cash, |p| p.sales_cash),
        (hf.sales_card, |p| p.sales_card),
        (hf.sales_other, |p| p.sales_other),
        (hf.returns_cash, |p| p.returns_cash),
        (hf.returns_card, |p| p.returns_card),
        (hf.returns_other, |p| p.returns_other),
        (hf.sales_rounding, |p| p.sales_rounding),
        (hf.returns_rounding, |p| p.returns_rounding),
    ];
    for (field, of) in totals {
        let days: Amount = by_day.values().map(of).sum();
        if of(&header) != days {
            errors.push(FieldError::new(
                ZReportTables::F.check_days.name(),
                format!(
                    "{DAYS_LABEL}: «{}» — сума днів {} не дорівнює підсумку Z-звіту {}",
                    field.label(),
                    format_amount_ua(days),
                    format_amount_ua(of(&header))
                ),
            ));
        }
    }
    Ok(())
}

/// Every row of the sales and returns belongs to a day of the split, and the rows of a day add up
/// to its totals.
fn check_rows_of_days(
    draft: &DocDraft<RetailSalesReport>,
    days: &[Date],
    by_day: &BTreeMap<Date, Payments>,
    errors: &mut Vec<FieldError>,
) {
    let mut sold: BTreeMap<Date, GrossAmount> = BTreeMap::new();
    let mut returned: BTreeMap<(Date, Pay), GrossAmount> = BTreeMap::new();
    for row in rows(draft) {
        // saturate: a blank day of the checks is the date of the Z-report (the hint of the field)
        let day = row.base.check_date.unwrap_or(draft.doc.date);
        if !days.contains(&day) {
            errors.push(row.error(
                ZLineBase::F.check_date,
                &format!(
                    "дня чеків {} немає в розбивці за днями чеків",
                    format_date_ua(day)
                ),
            ));
            continue;
        }
        // saturate: a blank amount is refused by the check of the row and adds nothing here
        let amount = row.base.amount.unwrap_or_default();
        match row.returned {
            None => *sold.entry(day).or_default() += amount,
            Some(line) => {
                *returned
                    .entry((day, Pay::of(line.payment_form)))
                    .or_default() += amount;
            }
        }
    }

    let table = ZReportTables::F.check_days.name();
    for (day, payments) in by_day {
        // saturate: a day without rows of sales sold nothing
        let rows = sold.get(day).copied().unwrap_or_default().amount();
        if rows != payments.sales_due() {
            errors.push(FieldError::new(
                table,
                format!(
                    "Продажі дня {}: сума рядків {} не дорівнює підсумку дня за формами оплати {}",
                    format_date_ua(*day),
                    format_amount_ua(rows),
                    format_amount_ua(payments.sales_due())
                ),
            ));
        }
        for pay in [Pay::Cash, Pay::Card, Pay::Other] {
            let rows = returned
                .get(&(*day, pay))
                .copied()
                // saturate: a day without rows of returns took nothing back
                .unwrap_or_default()
                .amount();
            if rows != payments.returns_due(pay) {
                errors.push(FieldError::new(
                    table,
                    format!(
                        "Повернення дня {} з формою оплати «{}»: сума рядків {} не дорівнює підсумку дня {}",
                        format_date_ua(*day),
                        pay.label(),
                        format_amount_ua(rows),
                        format_amount_ua(payments.returns_due(pay))
                    ),
                ));
            }
        }
    }
}
