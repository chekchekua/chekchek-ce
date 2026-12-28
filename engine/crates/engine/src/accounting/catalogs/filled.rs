//! The read-only fields of a card that the program fills from another card
//! ([`crate::meta::FieldMeta::fill_from`]: the unit of measure of a material beside its norm), as the
//! API returns them. The save stores such a value; a card saved before the field existed has none,
//! and the other card may have changed since. The responses therefore read the other card, and the
//! stored card does not change. A card version (`catalog.version.get`) is returned as stored.

use std::sync::Arc;

use serde_json::Value;

use crate::catalog::CatalogItem;
use crate::ctx::ReadCtx;
use crate::error::Result;
use crate::fields::{Fields, Row};
use crate::meta::FieldMeta;
use crate::meta::derived::blank;

/// Shows the read-only fields that the program fills from another card as that card has them now.
/// It is a method on the handle of the module's **own** catalog, so the other modules' catalogs
/// keep their responses.
pub trait FilledInResponses {
    /// The filled fields of the table parts of this catalog's cards follow their cards in the
    /// responses.
    fn filled_in_responses(self) -> Self;
}

impl FilledInResponses for crate::app::CatDecl<'_> {
    fn filled_in_responses(self) -> Self {
        self.computed(Arc::new(filled_columns))
    }
}

/// The filled columns of the table parts of a card.
fn filled_columns(ctx: &ReadCtx<'_>, item: &CatalogItem, data: &mut Row) -> Result<()> {
    let Some(meta) = ctx.app().catalog_meta(&item.catalog_type) else {
        return Ok(());
    };
    for table in &meta.tables {
        let filled = table.fields.iter().filter(|f| f.read_only && f.computed);
        let filled: Vec<&FieldMeta> = filled.filter(|f| !f.fill_from.is_empty()).collect();
        let rows = data.get_mut(&table.name).and_then(Value::as_array_mut);
        for row in rows.into_iter().flatten().filter_map(Value::as_object_mut) {
            for field in &filled {
                fill(ctx, field, row)?;
            }
        }
    }
    Ok(())
}

/// Fills `field` of a row from the first card that has a value for it; without one the row keeps
/// what is stored.
fn fill(ctx: &ReadCtx<'_>, field: &FieldMeta, row: &mut Row) -> Result<()> {
    for link in &field.fill_from {
        let Some(id) = row.get_id(&link.field)? else {
            continue;
        };
        let source = ctx.catalog_item_opt(&id)?;
        let value = source.and_then(|card| card.data.get(&link.attr).cloned());
        if let Some(value) = value.filter(|v| !blank(v)) {
            row.insert(field.name.clone(), value);
            return Ok(());
        }
    }
    Ok(())
}
