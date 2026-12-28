//! Д6 of the VAT return (J0215826): the rows of the applications with a complaint for the months of
//! the return (columns 2–9) and the number of sheets of the copies (`HEXPL`;
//! `crate::vat_return::complaint`), used by [`super::j0200126`].

use module_sdk_ledger::core_catalogs::CounterpartyData;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_profile::VatReturnPeriod;
use module_sdk_ledger::typed::{FieldSet, TypedRow};
use module_sdk_ledger::xml::FormData;
use module_sdk_ledger::xml::forms::{Int, J0215826, J0215826Code};

use crate::vat_return::complaint::{ComplaintHeader, ROWS_TABLE};
use crate::vat_return::queries::declaration;

/// The text of a field without the spaces around it, `None` if there is none.
fn filled(text: &Option<String>) -> Option<&str> {
    text.as_deref().map(str::trim).filter(|t| !t.is_empty())
}

/// Builds Д6 of `org` for the months of `span`.
pub(super) fn annex_d6(
    ctx: &ReadCtx<'_>,
    org: &Id,
    span: &VatReturnPeriod,
    code: J0215826Code,
) -> Result<FormData> {
    let mut f = J0215826::new();
    let mut n = 0u32;
    let mut sheets = 0i64;
    for doc in super::period::over(&declaration::months_of(span), |p| {
        crate::vat_return::complaint::posted_in(ctx, org, p)
    })? {
        sheets += ComplaintHeader::read_draft(&doc.header)
            .strict()?
            .sheets
            // saturate: a complaint without the number of sheets adds none
            .unwrap_or(0)
            .max(0);
        for r in doc.table(ROWS_TABLE)? {
            n += 1;
            f.T1RXXXXG2S.set(n, r.kind.label());
            let name = counterparty_name(ctx, r.counterparty.id())?;
            if !name.trim().is_empty() {
                f.T1RXXXXG3S.set(n, name.trim());
            }
            if let Some(ipn) = filled(&r.ipn) {
                f.T1RXXXXG4.set(n, Int::code(ipn));
            }
            f.T1RXXXXG5D.set(n, r.doc_date);
            if let Some(number) = filled(&r.doc_number) {
                f.T1RXXXXG6S.set(n, number);
            }
            f.T1RXXXXG7.set(n, r.base);
            f.T1RXXXXG8.set(n, r.vat);
            f.T1RXXXXG9S.set(n, r.description.trim());
        }
    }
    if sheets > 0 {
        f.HEXPL = Some(Int::from(sheets));
    }
    Ok(f.into_data(code))
}

/// The name of a counterparty for column 3: the full name of its card, else its short name;
/// blank for a card that is not found.
fn counterparty_name(ctx: &ReadCtx<'_>, id: Id) -> Result<String> {
    let Some(c) = ctx.catalog_item_opt(&id)? else {
        return Ok(String::new());
    };
    let full = c.data.read(CounterpartyData::F.full_name)?;
    // saturate: a card without the full name: the short name right below
    let full = full.unwrap_or_default();
    Ok(if full.trim().is_empty() { c.name } else { full })
}
