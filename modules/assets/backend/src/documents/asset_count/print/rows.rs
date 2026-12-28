//! The rows of a count as its two forms print them, with the book values at its moment.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;

use crate::documents::asset_count::{Book, CountResult, CountTables};
use crate::documents::common::display_bound;
use crate::domain::term::Months;
use crate::print::common::{Obj, printed, printed_text};
use crate::queries::state;

/// An asset of the count.
pub(crate) struct CountedAsset {
    pub obj: Obj,
    pub book: Book,
    /// The date of the commissioning, `""` if there is none.
    pub commissioned: String,
    /// The useful life in months, `""` for an asset without one.
    pub life: String,
    pub result: Option<CountResult>,
    pub note: String,
}

/// An asset found that is not on the books.
pub(crate) struct Found {
    pub name: String,
    pub description: String,
    pub fair_value: Amount,
}

pub(crate) fn counted_assets(ctx: &ReadCtx<'_>, doc: &Document) -> Result<Vec<CountedAsset>> {
    let at = display_bound(doc);
    let mut out = Vec::new();
    for row in doc.table_draft(CountTables::F.assets).strict()? {
        let Some(asset) = row.asset else { continue };
        let obj = Obj::load(ctx, &asset.id())?;
        let book = match &obj.card {
            Some(card) => Book::of(ctx, &doc.org, card, at)?,
            None => Book {
                cost: Amount::ZERO,
                accumulated: Amount::ZERO,
                residual: Amount::ZERO,
            },
        };
        out.push(CountedAsset {
            commissioned: state::usage(ctx, &doc.org, asset, at)?
                .commissioned_on
                .map_or_else(String::new, format::date),
            life: obj
                .card
                .as_ref()
                .filter(|c| c.life != Months::default())
                .map_or_else(String::new, |c| c.life.to_string()),
            obj,
            book,
            result: row.check_result,
            note: printed_text(row.note),
        });
    }
    Ok(out)
}

pub(crate) fn found_assets(doc: &Document) -> Result<Vec<Found>> {
    Ok(doc
        .table_draft(CountTables::F.surpluses)
        .strict()?
        .into_iter()
        .map(|r| Found {
            name: printed_text(r.name),
            description: printed_text(r.marks),
            fair_value: printed(r.fair_value),
        })
        .collect())
}
