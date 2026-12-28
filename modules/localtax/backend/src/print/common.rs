//! Helpers shared by the print forms of the module's documents: the template of a quarterly
//! calculation, the document's entries and the signatures.

use chrono::Datelike;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::{
    data,
    data::{Col, Frame, Signature, Table},
};
use serde::Serialize;

/// The template of «Розрахунок екологічного податку» and «Розрахунок рентної плати за воду».
pub(crate) const TEMPLATE: &str = include_str!("../../templates/calc.typ");

pub(crate) fn entries(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Value> {
    let mut t = Table::new(vec![
        Col::short("Дт"),
        Col::short("Кт"),
        Col::text("Зміст", 2),
        Col::number("Сума, грн"),
    ]);
    for e in ctx.document_entries(doc)? {
        t.row(vec![
            e.dr.clone(),
            e.cr.clone(),
            e.content.clone(),
            format::amount(e.amount),
        ]);
    }
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok(t.to_json())
}

pub(crate) fn signatures(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Vec<Signature>> {
    let org = ctx.organization(&doc.org, doc.date)?;
    Ok(Signature::accountant("Склав", &org)
        .into_iter()
        .chain([Signature::head("Перевірив", &org)])
        .collect())
}

/// The data for [`TEMPLATE`]: one of the module's quarterly calculations.
#[derive(Serialize)]
pub(crate) struct CalcFormData {
    pub frame: Frame,
    pub org: module_sdk_ledger::Party,
    pub title: &'static str,
    pub number: String,
    pub date: String,
    pub subtitle: String,
    /// `[label, value]` pairs under the title.
    pub info: Vec<[String; 2]>,
    pub lines: Value,
    /// `[label, amount]` pairs.
    pub totals: Vec<[String; 2]>,
    pub words: String,
    pub notes: Vec<String>,
    pub entries: Value,
    pub signatures: Vec<Signature>,
}

pub(crate) fn quarter_text(doc: &Document) -> String {
    format!(
        "за {} квартал {} р.",
        Period::of(doc.date).quarter(),
        doc.date.year()
    )
}
