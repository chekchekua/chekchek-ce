//! The rows of sales and returns of a Z-report.

use module_sdk_ledger::core_catalogs::ItemKind;
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocDraft, Kind};

use crate::documents::common::{path, row_msg};
use crate::documents::retail_sales_report::meta::{
    RETURNS_LABEL, RetailSalesReport, ReturnLine, ReturnLineDraft, SALES_LABEL, ZLineBase,
    ZLineBaseDraft, ZReportTables,
};
use crate::model::catalogs::Store;

/// A row of the sales or of the returns with its place in the document.
#[derive(Clone, Copy)]
pub(super) struct Row<'d> {
    table: &'static str,
    label: &'static str,
    index: usize,
    pub base: &'d ZLineBaseDraft,
    /// The return, `None` for a sale.
    pub returned: Option<&'d ReturnLineDraft>,
}

impl Row<'_> {
    /// An error of `field` of the row.
    pub fn error(&self, field: impl AsRef<str>, message: &str) -> FieldError {
        FieldError::new(
            path(self.table, self.index, field),
            row_msg(self.label, self.index, message),
        )
    }
}

/// The rows of the report: the sales, then the returns.
pub(super) fn rows(draft: &DocDraft<RetailSalesReport>) -> impl Iterator<Item = Row<'_>> {
    let t = ZReportTables::F;
    let sales = draft.tables.sales.iter().enumerate();
    let returns = draft.tables.returns.iter().enumerate();
    sales
        .map(move |(index, sale)| Row {
            table: t.sales.name(),
            label: SALES_LABEL,
            index,
            base: &sale.base,
            returned: None,
        })
        .chain(returns.map(move |(index, returned)| Row {
            table: t.returns.name(),
            label: RETURNS_LABEL,
            index,
            base: &returned.base,
            returned: Some(returned),
        }))
}

/// Checks every row by itself.
pub(super) fn check(
    draft: &DocDraft<RetailSalesReport>,
    ctx: &dyn PostingReads,
    store: Option<&Store>,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let itemised = store.is_none_or(|s| s.item_accounting || !s.at_sale_prices);
    for row in rows(draft) {
        check_item(&row, ctx, itemised, errors)?;
        check_amounts(&row, itemised, errors);
        check_sale_date(&row, draft.doc.date, errors);
    }
    Ok(())
}

/// The item of a row: goods, an own product or a service.
fn check_item(
    row: &Row<'_>,
    ctx: &dyn PostingReads,
    itemised: bool,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let field = ZLineBase::F.item;
    let Some(item) = row.base.item else {
        if itemised {
            errors.push(row.error(field, "не заповнено поле «Номенклатура»"));
        }
        return Ok(());
    };
    let Some(card) = ctx
        .catalog_item_opt(&item.id())?
        .filter(|card| card.catalog_type == Item::CODE)
    else {
        return Ok(());
    };

    if card.is_group {
        errors.push(row.error(
            field,
            &format!("«{}» — група номенклатури, оберіть товар", card.name),
        ));
    } else if matches!(
        ItemKind::of(&card)?,
        ItemKind::Material | ItemKind::LowValue
    ) {
        errors.push(row.error(
            field,
            &format!(
                "«{}» — не товар, не власна продукція і не послуга",
                card.name
            ),
        ));
    }
    Ok(())
}

/// The quantity and the sum of a row.
fn check_amounts(row: &Row<'_>, itemised: bool, errors: &mut Vec<FieldError>) {
    let base = ZLineBase::F;
    // saturate: a blank quantity is zero here and rejected just below as not positive
    let qty = row.base.qty.unwrap_or_default();
    if (itemised || row.base.item.is_some()) && !qty.is_positive() {
        errors.push(row.error(base.qty, "кількість має бути більшою за нуль"));
    } else if qty.is_negative() {
        errors.push(row.error(base.qty, "кількість не може бути від'ємною"));
    }

    // saturate: a blank amount is zero here and rejected just below
    let amount = row.base.amount.unwrap_or_default();
    if row.returned.is_some() && !amount.is_positive() {
        errors.push(row.error(base.amount, "сума повернення має бути більшою за нуль"));
    } else if amount.is_negative() {
        errors.push(row.error(base.amount, "сума не може бути від'ємною"));
    }
}

/// The goods returned were sold not later than the day of the return's checks.
fn check_sale_date(row: &Row<'_>, report_date: Date, errors: &mut Vec<FieldError>) {
    let Some(sold_on) = row.returned.and_then(|returned| returned.sale_date) else {
        return;
    };
    let (returned_on, message) = match row.base.check_date {
        Some(day) => (day, "дата продажу пізніша за дату чеків повернення"),
        None => (report_date, "дата продажу пізніша за дату Z-звіту"),
    };
    if sold_on > returned_on {
        errors.push(row.error(ReturnLine::F.sale_date, message));
    }
}
