//! A field that took over what the documents of its type used to say in «Коментар»
//! ([`FieldMeta::was_comment`]): the «Підстава» of an order, which the earlier releases printed from
//! the comment. The comment is a note of the accountant for himself and is not printed any more.
//!
//! The stored body tells the two apart by the key of the field alone:
//!
//! * no key: the document was saved before the field existed. It is shown and printed with its
//!   comment in the field ([`show`]), so the sheet repeats the signed one, and the accountant who
//!   opens the document sees in the field what the order says;
//! * a key, even a blank one: the document was saved with the field. A recalculation always writes
//!   the key ([`settle`]), so a blank «Підстава» of a new order stays blank whatever its comment is.
//!
//! The stored bodies are not rewritten.

use serde_json::Value;

use super::Document;
use crate::Result;
use crate::platform::meta::{DocumentTypeMeta, FieldMeta};

/// The fields of `meta` that took over the comment and have no key in `doc`.
fn absent<'m>(meta: &'m DocumentTypeMeta, doc: &Document) -> Vec<&'m FieldMeta> {
    meta.fields
        .iter()
        .filter(|f| f.was_comment && !doc.header.contains_key(&f.name))
        .collect()
}

/// Gives a stored document what its fields say to the reader: a field without a key says the
/// comment.
pub(crate) fn show(meta: &DocumentTypeMeta, doc: &mut Document) {
    for f in absent(meta, doc) {
        doc.header
            .insert(f.name.clone(), Value::String(doc.comment.clone()));
    }
}

/// Writes the missing keys of `doc` on a recalculation: what the stored version said ([`show`]) or
/// a blank for a new document. `stored` is read only if a key is missing.
pub(crate) fn settle(
    meta: &DocumentTypeMeta,
    doc: &mut Document,
    stored: impl FnOnce() -> Result<Option<Document>>,
) -> Result<()> {
    let missing = absent(meta, doc);
    if missing.is_empty() {
        return Ok(());
    }
    let mut said = stored()?;
    if let Some(old) = &mut said {
        show(meta, old);
    }
    for f in missing {
        let value = said
            .as_ref()
            .and_then(|old| old.header.get(&f.name).cloned())
            .unwrap_or_else(|| Value::String(String::new()));
        doc.header.insert(f.name.clone(), value);
    }
    Ok(())
}
