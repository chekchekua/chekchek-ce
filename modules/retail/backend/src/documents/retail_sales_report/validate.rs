//! The checks of a Z-report. Errors ([`DocInvariants`]): the header, the rows ([`rows`]), the split
//! of the shift by the days of its checks ([`days`]), the totals ([`totals`]), a duplicate fiscal
//! number. Warnings ([`warnings`]): shift length, cash order kind, fiscal VAT, returns without a
//! sale, service cash, goods sold without VAT that charge no liabilities ([`untaxed`]).

mod days;
mod rows;
mod totals;
mod untaxed;
mod warnings;

pub(super) use untaxed::untaxed_sales_warnings;
pub(super) use warnings::{service_cash_warnings, warnings};

use chrono::NaiveDateTime;
use module_sdk_ledger::cash::CashDeskData;
use module_sdk_ledger::kernel::{Currency, date_in_range};
use module_sdk_ledger::kinds::CashDesk;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocDraft, DocInvariants, Ref};

use super::RETAIL_SALES_REPORT;
use super::lines::{Payments, printed};
use super::meta::{RetailSalesReport, ZReportHeader, ZReportTables, desk_of};
use crate::documents::common::{store_field_name, store_for_validation};
use crate::model::catalogs::Store;

/// A moment of the shift as the Z-report prints it (05.12.2026 07:30).
const AS_PRINTED: &[&str] = &["%d.%m.%Y %H:%M", "%d.%m.%Y %H:%M:%S"];
/// The same with a year of two digits (05.12.26 07:30).
const SHORT_YEAR: &[&str] = &["%d.%m.%y %H:%M", "%d.%m.%y %H:%M:%S"];
/// A moment of the shift as the file of the ПРРО writes it (2026-12-05T07:30): the only notation
/// that older releases accepted.
const OF_FILE: &[&str] = &[
    "%Y-%m-%dT%H:%M:%S",
    "%Y-%m-%dT%H:%M",
    "%Y-%m-%d %H:%M:%S",
    "%Y-%m-%d %H:%M",
];

/// A moment of the shift. A year of two digits is of this century, as in the dates of the kernel
/// ([`module_sdk_ledger::kernel::dates::parse_written`]). `None` — not a time, or its year is out of
/// the range of the dates of the books.
pub(super) fn parse_datetime(s: &str) -> Option<NaiveDateTime> {
    // `%Y` reads the year 26 of «05.12.26» as a year of the first century: the short one is next.
    [AS_PRINTED, SHORT_YEAR, OF_FILE]
        .into_iter()
        .flat_map(|formats| readings(s, formats))
        .find(in_books)
}

/// Whether the text is a moment in the notation of older releases with a year out of the range of the
/// dates of the books («0206-11-11T08:00»).
pub(super) fn mistyped_year(s: &str) -> bool {
    parse_datetime(s).is_none() && readings(s, OF_FILE).next().is_some()
}

/// The moments that the formats read in the text.
fn readings(s: &str, formats: &[&str]) -> impl Iterator<Item = NaiveDateTime> {
    formats
        .iter()
        // saturate: tries the formats in turn; a text none of them reads is no date-time (reported by the caller)
        .filter_map(|f| NaiveDateTime::parse_from_str(s.trim(), f).ok())
}

fn in_books(moment: &NaiveDateTime) -> bool {
    date_in_range(moment.date())
}

fn digits(s: &str, n: usize) -> bool {
    s.len() == n && s.chars().all(|c| c.is_ascii_digit())
}

/// Posted or draft Z-reports of the same PRRO with the same fiscal number (except `doc`).
pub fn duplicates(
    ctx: &dyn PostingReads,
    doc: &Document,
    prro: &str,
    z: &str,
) -> Result<Vec<Document>> {
    let mut f = DocFilter {
        org: Some(doc.org),
        types: Some(vec![RETAIL_SALES_REPORT.into()]),
        include_deleted: Some(false),
        ..Default::default()
    };
    let k = ZReportHeader::K;
    f.where_.push(k.prro_fiscal_number.eq(&prro.to_string()));
    f.where_.push(k.z_fiscal_number.eq(&z.to_string()));
    Ok(ctx
        .all_documents(&f)?
        .into_iter()
        .filter(|d| d.id != doc.id && !d.deletion_mark)
        .collect())
}

/// The invariants of «Звіт про роздрібні продажі» (Z-звіт;
/// `module_sdk_ledger::typed::DocInvariants`).
impl DocInvariants for RetailSalesReport {
    type Reading = DocDraft<RetailSalesReport>;

    fn check_reads(
        draft: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        draft.strict_problems()?;
        let doc = &draft.doc;
        let store = store_for_validation(ctx, doc, draft.header.store.store, errors)?;
        let payments = Payments::of(doc)?;

        check_header_sums(draft, &payments, errors);
        check_fiscal_numbers(draft, ctx, errors)?;
        super::agent::check(draft, ctx, store.as_ref(), &payments, errors)?;
        check_shift_times(draft, errors);
        if draft.tables.sales.is_empty() && draft.tables.returns.is_empty() {
            errors.push(FieldError::new(
                ZReportTables::F.sales.name(),
                "Додайте рядки продажів або повернень Z-звіту",
            ));
        }
        days::check(draft, errors)?;
        rows::check(draft, ctx, store.as_ref(), errors)?;
        totals::check(draft, ctx, store.as_ref(), &payments, errors)?;
        if let Some(store) = &store {
            check_desk_currency(ctx, (draft.header.cash_desk, store), errors)?;
        }
        Ok(())
    }
}

/// The sums of the header: none is negative, and only cash is rounded.
fn check_header_sums(
    draft: &DocDraft<RetailSalesReport>,
    payments: &Payments,
    errors: &mut Vec<FieldError>,
) {
    let header = &draft.header;
    let hf = ZReportHeader::F;
    for (field, v) in [
        (hf.sales_cash, payments.sales_cash),
        (hf.sales_card, payments.sales_card),
        (hf.sales_other, payments.sales_other),
        (hf.returns_cash, payments.returns_cash),
        (hf.returns_card, payments.returns_card),
        (hf.returns_other, payments.returns_other),
        (hf.service_in, printed(header.service_in)),
        (hf.service_out, printed(header.service_out)),
        (hf.sales_excise, printed(header.sales_excise)),
        (hf.returns_excise, printed(header.returns_excise)),
    ] {
        if v.is_negative() {
            errors.push(FieldError::new(field.name(), "Сума не може бути від'ємною"));
        }
    }
    for (field, rounding, cash, what) in [
        (
            hf.sales_rounding,
            payments.sales_rounding,
            payments.sales_cash,
            "продажів",
        ),
        (
            hf.returns_rounding,
            payments.returns_rounding,
            payments.returns_cash,
            "повернень",
        ),
    ] {
        if !rounding.is_zero() && !cash.is_positive() {
            errors.push(FieldError::new(
                field.name(),
                format!(
                    "Заокруглюють лише готівку (Постанова НБУ № 25 п. 6), а {what} готівкою немає"
                ),
            ));
        }
    }
}

/// The fiscal numbers: the PRRO has ten digits, and the Z-report is entered once.
fn check_fiscal_numbers(
    draft: &DocDraft<RetailSalesReport>,
    ctx: &dyn PostingReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let hf = ZReportHeader::F;
    // saturate: a blank fiscal number is refused by the required field
    let prro = draft.header.prro_fiscal_number.clone().unwrap_or_default();
    if !prro.is_empty() && !digits(&prro, 10) {
        errors.push(FieldError::new(
            hf.prro_fiscal_number.name(),
            "Фіскальний номер ПРРО має містити 10 цифр",
        ));
    }
    // saturate: a blank fiscal number is refused by the required field and has no duplicates
    let z = draft.header.z_fiscal_number.clone().unwrap_or_default();
    if !prro.is_empty()
        && !z.is_empty()
        && let Some(d) = duplicates(ctx, &draft.doc, &prro, &z)?.first()
    {
        errors.push(FieldError::new(
            hf.z_fiscal_number.name(),
            format!(
                "Z-звіт № {z} ПРРО {prro} уже введено: {}",
                ctx.document_title(&d.id)?
                    .unwrap_or_else(|| d.number.clone())
            ),
        ));
    }
    Ok(())
}

/// The moments of the shift are readable. A year out of the range does not stop a report that is
/// already posted: an older release accepted it, and posting the month again must not stop at it (the
/// form warns, [`RetailNotice::ShiftYearMistyped`](crate::rules::notices::RetailNotice)).
fn check_shift_times(draft: &DocDraft<RetailSalesReport>, errors: &mut Vec<FieldError>) {
    let header = &draft.header;
    let hf = ZReportHeader::F;
    for (field, time) in [
        (hf.shift_opened_at, &header.shift_opened_at),
        (hf.shift_closed_at, &header.shift_closed_at),
    ] {
        if let Some(time) = time
            && parse_datetime(time).is_none()
            && !(draft.doc.is_posted() && mistyped_year(time))
        {
            errors.push(FieldError::new(
                field.name(),
                "Некоректні дата й час: очікується ДД.ММ.РРРР гг:хх, наприклад 05.12.2026 07:30",
            ));
        }
    }
}

/// The Z-report is in hryvnias, and so is its cash desk.
fn check_desk_currency(
    ctx: &dyn PostingReads,
    (chosen, store): (Option<Ref<CashDesk>>, &Store),
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    if let Some(desk) = desk_of(chosen, store)
        && let Some(card) = ctx.catalog_item_opt(&desk.id())?
        && let Some(currency) = card.data_draft::<CashDeskData>().strict()?.currency
        && ctx.catalog_item(&currency.id())?.code != Currency::UAH.as_str()
    {
        let (field, what) = if store.cash_desk == Some(desk) {
            (store_field_name(), "Каса магазину")
        } else {
            (ZReportHeader::F.cash_desk.name(), "Каса")
        };
        errors.push(FieldError::new(
            field,
            format!("{what} «{}» ведеться не в гривні", card.name),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_times() {
        assert!(parse_datetime("2026-11-10T08:00:00").is_some());
        assert!(parse_datetime("2026-11-10T21:05").is_some());
        assert_eq!(
            parse_datetime("10.11.2026 08:00"),
            parse_datetime("2026-11-10T08:00")
        );
        assert!(parse_datetime("10.11 08:00").is_none());
        assert_eq!(
            parse_datetime("10.11.26 08:00"),
            parse_datetime("2026-11-10T08:00")
        );
        assert!(parse_datetime("10.11.0206 08:00").is_none());

        assert!(mistyped_year("0206-11-10T08:00"));
        assert!(!mistyped_year("10.11.0206 08:00"));
        assert!(!mistyped_year("10.11 08:00"));
        assert!(!mistyped_year("10.11.26 08:00"));
    }
}
