//! The values of the fields of external services in a document or a card: stored under the flat
//! key `ext.<service>.<field>` of the header, of a row of a table part or of the data of a card.
//! No field of a module has a dot in its name, so the keys never meet.
//!
//! * **Saving** checks a new or changed value against the declaration of its service
//!   ([`super::defs`]): its kind, its limits, whether the reference exists; an undeclared key is
//!   1001 `UNKNOWN_FIELD`, like any other. A value the stored version already holds is not checked
//!   again: a document is saved and reposted the same way when the service has changed its
//!   declaration or has been removed.
//! * **A caller that does not know the services loses nothing**: a value of the header or of the
//!   card that the input does not name at all stays as stored; `null` or an empty text removes it.
//!   The rows of a table part are replaced as sent, like their other columns.
//! * **The books do not see them**: a posting gets the document without these values ([`lift`],
//!   [`without_values`]). A copied document starts without them: they describe the original.

use std::borrow::Cow;

use serde_json::Value;

use super::defs::{Definition, TargetKind};
use crate::ctx::ReadCtx;
use crate::document::Document;
use crate::error::{FieldError, Result};
use crate::fields::Row;
use crate::meta::unknown_keys::UNKNOWN_FIELD;
use crate::meta::{CatalogTypeMeta, DocumentTypeMeta, FieldKind, FieldMeta};
use crate::platform::meta::validation;

/// The beginning of every key of a value of a service.
pub const PREFIX: &str = "ext.";

/// The longest text value.
const MAX_TEXT: usize = 4_000;

/// Whether `key` holds a value of a service.
pub fn is_key(key: &str) -> bool {
    key.starts_with(PREFIX)
}

fn has_values(row: &Row) -> bool {
    row.keys().any(|k| is_key(k))
}

fn document_has_values(doc: &Document) -> bool {
    has_values(&doc.header) || doc.tables.values().flatten().any(has_values)
}

/// The values of `row`, taken out of it.
fn take(row: &mut Row) -> Row {
    if !has_values(row) {
        return Row::new();
    }
    let (values, rest) = std::mem::take(row)
        .into_iter()
        .partition::<Row, _>(|(k, _)| is_key(k));
    *row = rest;
    values
}

// ---- what the books do not see ----

/// The values taken out of a document for the time of its posting ([`lift`]).
pub(crate) struct Lifted {
    header: Row,
    tables: Vec<(String, Vec<Row>)>,
}

/// Takes the values of the services out of `doc`.
pub(crate) fn lift(doc: &mut Document) -> Lifted {
    if !document_has_values(doc) {
        return Lifted {
            header: Row::new(),
            tables: Vec::new(),
        };
    }
    Lifted {
        header: take(&mut doc.header),
        tables: doc
            .tables
            .iter_mut()
            .map(|(name, rows)| (name.clone(), rows.iter_mut().map(take).collect()))
            .collect(),
    }
}

impl Lifted {
    /// Puts the values back: a posting changes neither the rows nor their order.
    pub(crate) fn put_back(self, doc: &mut Document) {
        doc.header.extend(self.header);
        for (name, values) in self.tables {
            let Some(rows) = doc.tables.get_mut(&name) else {
                continue;
            };
            for (row, own) in rows.iter_mut().zip(values) {
                row.extend(own);
            }
        }
    }
}

/// `doc` without the values of the services; the same document when it has none.
pub(crate) fn without_values(doc: &Document) -> Cow<'_, Document> {
    if !document_has_values(doc) {
        return Cow::Borrowed(doc);
    }
    let mut bare = doc.clone();
    drop_values(&mut bare);
    Cow::Owned(bare)
}

/// Drops the values of the services (a copy of a document).
pub(crate) fn drop_values(doc: &mut Document) {
    lift(doc);
}

// ---- saving ----

/// Where a row is: the path and the pointer of its errors and how a message names it.
struct Place<'a> {
    path: &'a str,
    pointer: String,
    label: Option<&'a str>,
}

/// Checks and normalizes the values of `row` by `fields`; a value that one of the rows `stored`
/// already holds is left as it is.
fn check_row(
    ctx: &ReadCtx<'_>,
    fields: &[FieldMeta],
    row: &mut Row,
    stored: &[&Row],
    place: &Place<'_>,
    out: &mut Vec<FieldError>,
) -> Result<()> {
    row.retain(|k, v| !is_key(k) || !validation::blank(Some(v)));
    let new: Vec<String> = row
        .iter()
        .filter(|(k, v)| is_key(k) && !stored.iter().any(|s| s.get(*k) == Some(*v)))
        .map(|(k, _)| k.clone())
        .collect();

    for key in new {
        let Some(field) = fields.iter().find(|f| f.name == key) else {
            out.push(undeclared(&key, place));
            continue;
        };
        let field = std::slice::from_ref(field);
        validation::normalize_values(field, row);
        validation::validate_values(ctx, field, row, place.path, place.label, false, out)?;
        out.extend(too_long(field, row, place));
    }
    Ok(())
}

fn undeclared(key: &str, place: &Place<'_>) -> FieldError {
    let mut e = FieldError::new(
        validation::path(place.path, key),
        validation::message(
            place.label,
            format!("Невідоме поле «{key}»: жоден сервіс його тут не оголосив"),
        ),
    )
    .with_code(UNKNOWN_FIELD);
    // A code of a service or of a field has neither `~` nor `/`, but an undeclared key may.
    let token = key.replace('~', "~0").replace('/', "~1");
    e.pointer = Some(format!("{}/{token}", place.pointer));
    e
}

fn too_long(field: &[FieldMeta], row: &Row, place: &Place<'_>) -> Option<FieldError> {
    let f = field.first()?;
    if !matches!(f.kind, FieldKind::String | FieldKind::Text) {
        return None;
    }
    let long = matches!(row.get(&f.name), Some(Value::String(s)) if s.chars().count() > MAX_TEXT);
    long.then(|| {
        FieldError::new(
            validation::path(place.path, &f.name),
            validation::message(
                place.label,
                format!("Поле «{}»: не більше {MAX_TEXT} символів", f.label),
            ),
        )
    })
}

/// Gives `row` the stored values it does not name.
fn keep_unnamed(row: &mut Row, stored: &Row) {
    for (k, v) in stored.iter().filter(|(k, _)| is_key(k)) {
        if !row.contains_key(k) {
            row.insert(k.clone(), v.clone());
        }
    }
}

fn metas(defs: &[Definition], table: Option<&str>) -> Vec<FieldMeta> {
    defs.iter().flat_map(|d| d.metas(table)).collect()
}

/// Checks the values of the services in the document being saved over its version `stored`, and
/// returns every error at once.
pub(crate) fn check_document(
    ctx: &ReadCtx<'_>,
    meta: &DocumentTypeMeta,
    doc: &mut Document,
    stored: Option<&Document>,
) -> Result<Vec<FieldError>> {
    if let Some(old) = stored {
        keep_unnamed(&mut doc.header, &old.header);
    }
    if !document_has_values(doc) {
        return Ok(Vec::new());
    }

    let defs = ctx.ext_definitions_of(TargetKind::Document, &doc.doc_type)?;
    let mut out = Vec::new();
    let header: Vec<&Row> = stored.iter().map(|o| &o.header).collect();
    let place = Place {
        path: "",
        pointer: "/header".into(),
        label: None,
    };
    check_row(
        ctx,
        &metas(&defs, None),
        &mut doc.header,
        &header,
        &place,
        &mut out,
    )?;

    for t in &meta.tables {
        let fields = metas(&defs, Some(&t.name));
        // Rows move, so a value is compared with those of every stored row.
        let before: Vec<&Row> = stored.iter().flat_map(|o| o.rows(&t.name)).collect();
        let Some(rows) = doc.tables.get_mut(&t.name) else {
            continue;
        };
        for (i, row) in rows.iter_mut().enumerate().filter(|(_, r)| has_values(r)) {
            let label = format!("{}, рядок {}", t.label, i + 1);
            let place = Place {
                path: &format!("{}[{i}]", t.name),
                pointer: format!("/tables/{}/{i}", t.name),
                label: Some(&label),
            };
            check_row(ctx, &fields, row, &before, &place, &mut out)?;
        }
    }
    Ok(out)
}

/// [`check_document`] for the data of a card.
pub(crate) fn check_card(
    ctx: &ReadCtx<'_>,
    meta: &CatalogTypeMeta,
    data: &mut Row,
    stored: Option<&Row>,
) -> Result<Vec<FieldError>> {
    if let Some(old) = stored {
        keep_unnamed(data, old);
    }
    let mut tables: Vec<(&crate::meta::TableMeta, &str)> = Vec::new();
    for t in &meta.tables {
        let used = matches!(data.get(&t.name), Some(Value::Array(rows))
            if rows.iter().filter_map(Value::as_object).any(has_values));
        if used {
            tables.push((t, t.name.as_str()));
        }
    }
    if !has_values(data) && tables.is_empty() {
        return Ok(Vec::new());
    }

    let defs = ctx.ext_definitions_of(TargetKind::Catalog, &meta.code)?;
    let mut out = Vec::new();
    for (t, name) in tables {
        let fields = metas(&defs, Some(name));
        let before: Vec<&Row> = stored
            .and_then(|s| s.get(name))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .collect();
        let Some(Value::Array(rows)) = data.get_mut(name) else {
            continue;
        };
        for (i, row) in rows.iter_mut().enumerate() {
            let Some(row) = row.as_object_mut() else {
                continue;
            };
            let label = format!("{}, рядок {}", t.label, i + 1);
            let place = Place {
                path: &format!("data.{name}[{i}]"),
                pointer: format!("/data/{name}/{i}"),
                label: Some(&label),
            };
            check_row(ctx, &fields, row, &before, &place, &mut out)?;
        }
    }
    let header: Vec<&Row> = stored.into_iter().collect();
    let place = Place {
        path: "data",
        pointer: "/data".into(),
        label: None,
    };
    check_row(ctx, &metas(&defs, None), data, &header, &place, &mut out)?;
    Ok(out)
}

// ---- showing ----

/// Adds the display values (`<key>$`: the name of a chosen item, the label of a list value) of the
/// services' fields to a document shown by the API.
pub(crate) fn enrich_document(ctx: &ReadCtx<'_>, doc: &mut Document) -> Result<()> {
    if !document_has_values(doc) {
        return Ok(());
    }
    let defs = ctx.ext_definitions_of(TargetKind::Document, &doc.doc_type)?;
    enrich_row(ctx, &metas(&defs, None), &mut doc.header)?;
    for (name, rows) in &mut doc.tables {
        let fields = metas(&defs, Some(name));
        for row in rows.iter_mut().filter(|r| has_values(r)) {
            enrich_row(ctx, &fields, row)?;
        }
    }
    Ok(())
}

/// [`enrich_document`] for the data of a card.
pub(crate) fn enrich_card(ctx: &ReadCtx<'_>, catalog: &str, data: &mut Row) -> Result<()> {
    if !has_values(data) {
        return Ok(());
    }
    let defs = ctx.ext_definitions_of(TargetKind::Catalog, catalog)?;
    enrich_row(ctx, &metas(&defs, None), data)
}

/// The display values of one row. A value stored under an earlier declaration of its field may be
/// of another kind: it is shown as it is.
fn enrich_row(ctx: &ReadCtx<'_>, fields: &[FieldMeta], row: &mut Row) -> Result<()> {
    for f in fields {
        if matches!(row.get(&f.name), Some(Value::String(_))) {
            validation::enrich(ctx, std::slice::from_ref(f), row)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn doc() -> Document {
        let mut d = Document::new(
            "t",
            kernel::Id::new(),
            chrono::NaiveDate::from_ymd_opt(2026, 1, 15).unwrap(),
        );
        d.header.insert("note".into(), json!("н"));
        d.header.insert("ext.crm.deal".into(), json!("17"));
        d.rows_mut("goods").push(Row::from_iter([
            ("qty".to_string(), json!("1")),
            ("ext.crm.stage".to_string(), json!("A")),
        ]));
        d.rows_mut("goods")
            .push(Row::from_iter([("qty".to_string(), json!("2"))]));
        d
    }

    #[test]
    fn what_a_posting_gets_has_no_value_of_a_service_and_the_document_keeps_them() {
        let original = doc();
        let mut posted = original.clone();
        let lifted = lift(&mut posted);
        assert!(!document_has_values(&posted));
        assert_eq!(posted.rows("goods").len(), 2);
        assert_eq!(*without_values(&original), posted);
        lifted.put_back(&mut posted);
        assert_eq!(posted.body(), original.body());
    }

    #[test]
    fn a_document_without_values_is_not_copied() {
        let mut d = doc();
        drop_values(&mut d);
        assert!(matches!(without_values(&d), Cow::Borrowed(_)));
    }
}
