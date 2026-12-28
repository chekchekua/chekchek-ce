//! What the print forms of the low-value items in use share (besides the template of an act,
//! [`super::act`]): the table of items with the item number and the unit.
//!
//! No standard form is in force: наказ Мінстату № 145 (МШ-1…МШ-8) lost force by наказ Держстату від
//! 22.10.2021 № 266 п. 2. The forms are the program's own, with the mandatory details of a primary
//! document (ст. 9 ч. 2 Закону № 996-XIV): the title and the date, the enterprise, the content, the
//! quantity and unit, the positions, names and signatures of the persons in charge.

use module_sdk_ledger::kinds::Division;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Col, Table};
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::Ref;

use super::common::{cell, item_text};
use crate::documents::low_value::InUseLineDraft;

/// The columns every form begins with.
pub(crate) fn item_columns() -> Vec<Col> {
    vec![
        Col::center("№"),
        Col::text("Найменування предмета", 2),
        Col::center("Номенкл. номер"),
        Col::center("Од. вим."),
        Col::number("Кількість"),
    ]
}

/// The rows of a transfer or a disposal.
pub(crate) fn in_use_table(ctx: &PrintCtx<'_>, rows: &[InUseLineDraft]) -> Result<Table> {
    let mut table = Table::new(item_columns());
    for (i, row) in rows.iter().enumerate() {
        let item = item_text(ctx, row.item)?;
        table.row(vec![
            (i + 1).to_string(),
            item.name,
            item.code,
            item.unit,
            cell(row.qty, format::qty),
        ]);
    }
    Ok(table)
}

/// The name of the place, or a blank.
pub(crate) fn place_text(ctx: &PrintCtx<'_>, place: Option<Ref<Division>>) -> Result<String> {
    match place {
        Some(d) => ctx.repr(&d.id().to_string()),
        None => Ok(String::new()),
    }
}
