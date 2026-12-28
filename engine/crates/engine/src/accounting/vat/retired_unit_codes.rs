//! The column «VIN / IMEI» of an earlier release, in the databases that hold its codes.
//! The column is out of the program until the form of the tax invoice gets a графа for them; the
//! codes typed there are kept where the accountant sees and edits them:
//!
//! * a tax invoice and an adjustment: in the description of the row, in the very words the earlier
//!   version put into графа 2 of the file and of the print form («Смартфон Альфа; IMEI:
//!   490154203237518»), so a file made again for a submitted document is the same;
//! * any other document (a sale, a Z-report) and a row of an adjustment that corrects a row of the
//!   invoice (its codes are those of the units returned, and its description is that of the units
//!   left): in the comment of the document, by the table and the number of the row.
//!
//! The number of IMEI per unit in the card of an item stays in the history of the card: nothing in
//! the program reads it.

use serde_json::Value;

use crate::Result;
use crate::ctx::WriteCtx;
use crate::fields::Row;
use crate::platform::app::{App, CoreBuilder, Seed};
use crate::platform::document::Document;
use crate::platform::meta::derived;

const CODES: &str = "unitCodes";
const CONFIRMED: &str = "unitCodesConfirmed";
const SHOWN: &str = "unitCodesShown";
const IMEI_PER_UNIT: &str = "imeiPerUnit";
/// The description of a row of a tax document.
const DESCRIPTION: &str = "description";
/// The row of the tax invoice that a row of an adjustment corrects.
const INVOICE_LINE: &str = "invoiceLine";

/// Registers the seeder that moves the codes in a database of an earlier release, and its rule for a
/// version of a document written by that release and restored.
pub(crate) fn register(app: &mut CoreBuilder<'_>) {
    app.seed(Seed::changing_rows(
        "engine.retired_unit_codes",
        9,
        move_codes,
    ));
    app.retired_fields(of_document);
}

fn move_codes(ctx: &mut WriteCtx<'_>) -> Result<()> {
    ctx.rewrite_documents_with(
        CODES,
        "Колонки «VIN / IMEI» більше немає: коди перенесено в опис рядка або в коментар документа",
        of_document,
    )?;
    ctx.rewrite_cards_with(IMEI_PER_UNIT, |item| {
        item.data.remove(IMEI_PER_UNIT);
    })
}

/// Moves the codes of a document.
fn of_document(app: &App, doc: &mut Document) {
    let meta = app.document_meta(&doc.doc_type);
    doc.header.remove(SHOWN);
    let mut noted: Vec<String> = Vec::new();
    for (table, rows) in doc.tables.iter_mut() {
        let meta = meta.and_then(|m| m.tables.iter().find(|t| t.name == *table));
        let described = meta.is_some_and(|t| t.fields.iter().any(|f| f.name == DESCRIPTION));
        // The type of a module that is not in the build: the table by its key.
        let label = match meta {
            Some(t) => t.label.as_str(),
            None => table.as_str(),
        };
        for (n, row) in (1..).zip(rows.iter_mut()) {
            if described && !corrects_a_row(row) {
                to_description(row);
            } else if let Some(codes) = take(row) {
                noted.push(format!("{label}, рядок {n}: {codes}"));
            }
        }
    }
    if !noted.is_empty() {
        let note = noted.join("; ");
        doc.comment = match doc.comment.trim() {
            "" => note,
            own => format!("{own}\n{note}"),
        };
    }
}

/// Whether a row of an adjustment corrects a row of the tax invoice, so that its codes (of the units
/// returned) are not those of the new row.
pub fn corrects_a_row(row: &Row) -> bool {
    row.get(INVOICE_LINE).is_some_and(|v| !derived::blank(v))
}

/// Drops the codes of a row, kept elsewhere.
pub fn drop_codes(row: &mut Row) {
    take(row);
}

/// Moves the codes of a row of a tax invoice or of an adjustment into its description.
pub fn to_description(row: &mut Row) {
    let Some(codes) = take(row) else {
        return;
    };
    let text = match row.get(DESCRIPTION).and_then(Value::as_str).map(str::trim) {
        Some(own) if !own.is_empty() => format!("{own}; {codes}"),
        _ => codes,
    };
    // Taken, or the rule of the field would write the name of the item over it.
    derived::set_taken_value(row, DESCRIPTION, Value::String(text));
}

/// Takes the codes out of a row: «IMEI: 490154203237518, 352099001761481».
fn take(row: &mut Row) -> Option<String> {
    row.remove(CONFIRMED);
    let codes = row.remove(CODES)?;
    let codes = codes.as_str().map(str::trim).filter(|c| !c.is_empty())?;
    Some(format!("{}: {codes}", kind_of(codes)))
}

/// The kind of the codes for the accountant, by the first one that has the form of a kind.
fn kind_of(codes: &str) -> &'static str {
    for c in codes.split([',', '/']).map(str::trim) {
        match c.len() {
            15 if c.bytes().all(|b| b.is_ascii_digit()) => return "IMEI",
            17 if c.bytes().all(|b| b.is_ascii_alphanumeric()) => return "VIN-код",
            _ => {}
        }
    }
    // Only codes of an old or a home-built vehicle.
    "VIN-код / IMEI"
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMEI: &str = "490154203237518, 352099001761481";

    /// A row with these fields: the retired ones have no type any more.
    fn row(fields: &[(&str, Value)]) -> Row {
        let field = |(name, v): &(&str, Value)| (name.to_string(), v.clone());
        fields.iter().map(field).collect()
    }

    #[test]
    fn the_codes_of_a_tax_invoice_go_to_the_description() {
        let qty = ("qty", Value::from("2"));
        let mut r = row(&[
            (DESCRIPTION, Value::from("Смартфон Альфа")),
            (CODES, Value::from(IMEI)),
            (CONFIRMED, Value::Bool(true)),
            qty.clone(),
        ]);
        to_description(&mut r);
        let mut described = row(std::slice::from_ref(&qty));
        let text = Value::from(format!("Смартфон Альфа; IMEI: {IMEI}"));
        derived::set_taken_value(&mut described, DESCRIPTION, text);
        assert_eq!(r, described);
        // A return: the codes are those of the phones returned.
        assert!(corrects_a_row(&row(&[(INVOICE_LINE, Value::from(1))])));
        assert!(!corrects_a_row(&row(&[qty])));
        // Once: a row without codes is left as it is.
        let before = r.clone();
        to_description(&mut r);
        assert_eq!(r, before);
    }

    #[test]
    fn the_kind_is_read_from_the_codes() {
        assert_eq!(kind_of("WVWZZZ1KZ6W612305"), "VIN-код");
        assert_eq!(kind_of("12345, 350000000000014/350000000000022"), "IMEI");
        assert_eq!(kind_of("ABC-123"), "VIN-код / IMEI");
    }
}
