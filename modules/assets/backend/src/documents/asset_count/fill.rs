//! The command «Заповнити за даними обліку» of the count form (`assets.count.fill`).

use std::collections::BTreeSet;

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Ref, TypedRow};

use super::{CountHeader, CountLine, CountResult, CountTables};
use crate::documents::common::display_bound;
use crate::queries::location::location;
use crate::queries::state;

/// Adds the assets on the books at the moment of the count, those of the division and of the
/// responsible person of the header; the rows already there stay as they are.
pub fn fill_count(ctx: &ReadCtx<'_>, doc: &mut Document) -> Result<()> {
    let (org, at) = (doc.org, display_bound(doc));
    let h = CountHeader::read_draft(&doc.header).strict()?;
    let table = CountTables::F.assets;
    let present: BTreeSet<Ref<FixedAsset>> = doc
        .table_draft(table)
        .strict()?
        .into_iter()
        .filter_map(|r| r.asset)
        .collect();

    let mut on_books = state::assets_in_use(ctx, &org, at)?;
    on_books.extend(state::assets_held_for_sale(ctx, &org, at)?);
    let names = ctx.names();
    let mut missing = Vec::new();
    for asset in on_books {
        if present.contains(&asset) {
            continue;
        }
        let place = location(ctx, &org, asset, at)?;
        let counted = (h.division.is_none() || h.division == place.division)
            && (h.responsible.is_none() || h.responsible == place.responsible);
        if counted {
            missing.push((names.sort_key(&asset.id().to_string()), asset));
        }
    }
    missing.sort();

    let rows = doc.rows_mut(table.name());
    for (_, asset) in missing {
        let mut row = Row::new();
        row.write(CountLine::F.asset, asset);
        row.write(CountLine::F.check_result, CountResult::Present);
        rows.push(row);
    }
    Ok(())
}
