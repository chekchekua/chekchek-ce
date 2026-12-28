//! What the books say now against a posted report: the documents of its month were changed after it
//! was made, so the report filed must be clarified (Закон № 3817-IX, ст. 72; Порядок, розд. II).

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kinds::Warehouse;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use super::filed::month_of;
use super::turnover::{calculate, tables_of};
use crate::documents::turnover_report::model::{PlaceRow, ReportTables, TurnoverRow};
use crate::domain::columns::Column;
use crate::model::catalogs::ProductKind;

/// The cells of section I whose value the books now give differently, and the changed balances of
/// the warehouses, as texts.
pub fn since(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<String>> {
    let Some(month) = month_of(doc)? else {
        return Ok(Vec::new());
    };
    let made = tables_of(doc)?;
    let now = calculate(ctx, &doc.org, month, &made)?;
    let mut changes = cells(ctx, &made, &now)?;
    if changes.is_empty() && volumes(&made) != volumes(&now) {
        changes.push("залишки за місцями зберігання".into());
    }
    Ok(changes)
}

/// The volumes of section III.
fn volumes(tables: &ReportTables) -> Vec<(Ref<Warehouse>, Ref<ProductKind>, Exact)> {
    let row = |p: &PlaceRow| (p.warehouse, p.product_kind, p.volume);
    let mut rows: Vec<_> = tables.places.iter().map(row).collect();
    rows.sort_by_key(|(warehouse, kind, _)| (*warehouse, *kind));
    rows
}

fn cells(ctx: &dyn PostingReads, made: &ReportTables, now: &ReportTables) -> Result<Vec<String>> {
    let by_kind = |rows: &[TurnoverRow]| -> BTreeMap<Ref<ProductKind>, TurnoverRow> {
        rows.iter().map(|r| (r.product_kind, r.clone())).collect()
    };
    let (made, now) = (by_kind(&made.turnover), by_kind(&now.turnover));
    let mut kinds: Vec<_> = made.keys().chain(now.keys()).copied().collect();
    kinds.sort();
    kinds.dedup();

    let mut out = Vec::new();
    for kind in kinds {
        let (before, after) = (made.get(&kind), now.get(&kind));
        let Some(unit) = before.or(after).map(|row| row.unit) else {
            continue;
        };
        let cell = |row: Option<&TurnoverRow>, column| match row {
            Some(row) => row.cell(column),
            None => Exact::ZERO,
        };
        let name = ctx.catalog_item(&kind.id())?.name;
        for column in Column::ALL.iter().copied() {
            let (before, after) = (cell(before, column), cell(after, column));
            if before != after {
                out.push(format!(
                    "{name}, графа «{}»: у звіті {}, за документами {}",
                    column.label(),
                    unit.text(before),
                    unit.text(after)
                ));
            }
        }
    }
    Ok(out)
}
