//! The totals of a Z-report against its rows: the sales and the returns by the forms of payment,
//! then the fiscal totals of the tax groups.

use module_sdk_ledger::core_catalogs::VAT_RATES;
use module_sdk_ledger::kernel::{GrossAmount, format_amount_ua};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::DocDraft;
use module_sdk_ledger::vat::VatRate;

use crate::documents::retail_sales_report::excise;
use crate::documents::retail_sales_report::lines::{
    LineKind, Payments, TaxGroup, ZLine, compute, lines_total, tax_groups,
};
use crate::documents::retail_sales_report::meta::{
    Pay, RetailSalesReport, ZReportHeader, ZReportTables,
};
use crate::model::catalogs::Store;

pub(super) fn check(
    draft: &DocDraft<RetailSalesReport>,
    ctx: &dyn PostingReads,
    store: Option<&Store>,
    payments: &Payments,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let doc = &draft.doc;
    check_sales(draft, payments, errors);
    check_returns(draft, payments, errors);

    check_excise(ctx, doc, store, errors)?;

    let taxes = ZReportTables::F.taxes.name();
    if ctx.is_vat_payer(&doc.org, doc.date)? && !doc.rows(taxes).is_empty() {
        let lines = compute(ctx, doc, store, false)?;
        check_tax_groups(doc, &lines, errors)?;
    }
    Ok(())
}

/// The words of a total compared with the rows when the cash of the checks was rounded.
fn before_rounding(rounding: Amount) -> &'static str {
    if rounding.is_zero() {
        ""
    } else {
        " до заокруглення"
    }
}

/// The rows of the sales add up to the payments.
fn check_sales(
    draft: &DocDraft<RetailSalesReport>,
    payments: &Payments,
    errors: &mut Vec<FieldError>,
) {
    let rows = lines_total(draft.tables.sales.iter().map(|sale| sale.base.amount)).amount();
    if rows != payments.sales_due() {
        errors.push(FieldError::new(
            ZReportTables::F.sales.name(),
            format!(
                "Сума рядків продажу ({}) не дорівнює підсумку Z-звіту за формами оплати{} ({})",
                format_amount_ua(rows),
                before_rounding(payments.sales_rounding),
                format_amount_ua(payments.sales_due())
            ),
        ));
    }
}

/// The rows of the returns add up to the payments of every form.
fn check_returns(
    draft: &DocDraft<RetailSalesReport>,
    payments: &Payments,
    errors: &mut Vec<FieldError>,
) {
    let hf = ZReportHeader::F;
    for (pay, field) in [
        (Pay::Cash, hf.returns_cash),
        (Pay::Card, hf.returns_card),
        (Pay::Other, hf.returns_other),
    ] {
        let returned = draft
            .tables
            .returns
            .iter()
            .filter(|returned| Pay::of(returned.payment_form) == pay);
        let rows = lines_total(returned.map(|returned| returned.base.amount)).amount();
        let due = payments.returns_due(pay);
        if rows != due {
            errors.push(FieldError::new(
                field.name(),
                format!(
                    "Сума рядків повернень з формою оплати «{}» ({}) не дорівнює підсумку Z-звіту{} ({})",
                    pay.label(),
                    format_amount_ua(rows),
                    before_rounding(due - payments.returns_of(pay)),
                    format_amount_ua(due)
                ),
            ));
        }
    }
}

/// The fiscal excise of the Z-report has rows with goods of the retail excise to belong to.
fn check_excise(
    ctx: &dyn PostingReads,
    doc: &Document,
    store: Option<&Store>,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let fiscal = excise::fiscal(doc)?;
    if fiscal.is_blank() {
        return Ok(());
    }
    let lines = compute(ctx, doc, store, false)?;
    let hf = ZReportHeader::F;
    for (field, sum, sales, what) in [
        (hf.sales_excise, fiscal.sales, true, "продажів"),
        (hf.returns_excise, fiscal.returns, false, "повернень"),
    ] {
        let of_goods = lines
            .iter()
            .any(|line| line.excise.is_some() && (line.kind == LineKind::Sale) == sales);
        if sum.is_some() && !of_goods {
            errors.push(FieldError::new(
                field.name(),
                format!(
                    "Серед рядків {what} немає пива й алкогольних напоїв, а Z-звіт має акцизний податок: перевірте код УКТ ЗЕД у картках номенклатури"
                ),
            ));
        }
    }
    Ok(())
}

/// The rows add up to the fiscal totals of the tax groups.
fn check_tax_groups(doc: &Document, lines: &[ZLine], errors: &mut Vec<FieldError>) -> Result<()> {
    let groups = tax_groups(doc)?;
    let mut rates: Vec<VatRate> = lines.iter().map(|line| line.rate).collect();
    rates.extend(groups.keys().copied());
    rates.sort();
    rates.dedup();

    for rate in rates {
        // saturate: a rate that only the rows have is absent from the Z-report: its totals are zero
        let fiscal: TaxGroup = groups.get(&rate).copied().unwrap_or_default();
        let of_rows = |sales: bool| -> GrossAmount {
            lines
                .iter()
                .filter(|line| line.rate == rate && (line.kind == LineKind::Sale) == sales)
                .map(|line| line.amount)
                .sum()
        };
        for (what, rows, fiscal) in [
            ("Продажі", of_rows(true), fiscal.sales_gross),
            ("Повернення", of_rows(false), fiscal.returns_gross),
        ] {
            if rows != fiscal {
                errors.push(FieldError::new(
                    ZReportTables::F.taxes.name(),
                    format!(
                        "{what} за ставкою «{}»: сума рядків {} не дорівнює фіскальному підсумку {}",
                        rate_label(rate),
                        format_amount_ua(rows.amount()),
                        format_amount_ua(fiscal.amount())
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// The label of a rate in the tax groups (`VAT_RATES`), or its code for a rate that is not one of
/// them (a seller who is not a payer).
fn rate_label(rate: VatRate) -> &'static str {
    let code = rate.code();
    match VAT_RATES.iter().find(|(c, _)| *c == code) {
        Some((_, label)) => label,
        None => code,
    }
}
