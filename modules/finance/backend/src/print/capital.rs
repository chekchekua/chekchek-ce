//! What the print forms of the documents of the authorized capital share: the data of the template
//! `capital_document.typ` with the mandatory details of ст. 9 Закону № 996-XIV (the title, number and
//! date, the organization, the content and the measures of the operation, the persons responsible).

use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::correspondence::Correspondence;
use module_sdk_ledger::print::data;
use module_sdk_ledger::print::{format, words};
use serde::Serialize;

const TEMPLATE: &str = include_str!("../../templates/capital_document.typ");

/// The part of a form that its document gives.
pub(crate) struct CapitalForm {
    pub title: &'static str,
    /// The facts of the operation: label and value.
    pub info: Vec<(&'static str, String)>,
    /// The table of the document, `Value::Null` without one.
    pub rows: Value,
    pub total: Amount,
    pub note: &'static str,
    /// The person who hands the property over, for an act signed by both parties: the role and the
    /// name.
    pub from: Option<(&'static str, SignatoryName)>,
}

#[derive(Serialize)]
struct Data<'a> {
    frame: Value,
    title: &'a str,
    number: &'a str,
    date: String,
    org: &'a Party,
    info: Vec<(&'a str, String)>,
    rows: Value,
    entries: Vec<String>,
    words: String,
    note: &'a str,
    signatures: Vec<Value>,
}

/// Builds the form of a document.
pub(crate) fn source(ctx: &PrintCtx<'_>, doc: &Document, form: CapitalForm) -> Result<PrintSource> {
    let org = ctx.organization(&doc.org, doc.date)?;
    let mut signatures = vec![data::head_signature("Керівник", &org)];
    signatures.push(match form.from {
        Some((role, name)) => data::signature(role, "Учасник", &name),
        None => data::accountant_signature("", &org),
    });
    let data = Data {
        frame: data::document_frame(ctx, doc, form.title),
        title: form.title,
        number: &doc.number,
        date: format::date_long(doc.date),
        org: &org,
        info: form.info,
        rows: form.rows,
        entries: Correspondence::document(ctx, doc)?.lines(),
        words: words::words_uah(form.total),
        note: form.note,
        signatures,
    };
    Ok(PrintSource::new(
        TEMPLATE,
        serde_json::to_value(&data)?,
        data::document_file_name(form.title, doc),
    ))
}
