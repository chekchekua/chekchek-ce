//! What the print forms of the waybill, the write-off act and the norm order share: the
//! document of the input, names, litres and numbers as typed.

use module_sdk_ledger::prelude::*;

use crate::domain::norms::{self, Number};

/// The document a form prints (an internal error for another input).
pub(crate) fn document<'a>(input: PrintInput<'a>, title: &str) -> Result<&'a Document> {
    match input {
        PrintInput::Document(doc) => Ok(doc),
        PrintInput::Report { .. } | PrintInput::CatalogItem(_) => {
            Err(Error::internal(format!("«{title}» друкується з документа")))
        }
    }
}

/// The name of a catalog item or document (`""` without one).
pub(crate) fn name(ctx: &PrintCtx<'_>, id: Option<Id>) -> Result<String> {
    match id {
        Some(i) => ctx.repr(&i.to_string()),
        None => Ok(String::new()),
    }
}

/// A field of a draft as text (`""` when it is empty: the paper is filled in by hand).
pub(crate) fn or_blank(value: Option<impl ToString>) -> String {
    match value {
        Some(value) => value.to_string(),
        None => String::new(),
    }
}

/// Litres with two decimals: «25,44», «68,00».
pub(crate) fn litres(q: Qty) -> String {
    norms::litres(q)
}

/// Litres of a field (`""` when it is empty).
pub(crate) fn litres_opt(q: Option<Qty>) -> String {
    or_blank(q.map(litres))
}

/// A number of a field as typed: «120», «0,5» (`""` when it is empty).
pub(crate) fn plain(v: Option<impl Number>) -> String {
    or_blank(v.map(norms::plain))
}
