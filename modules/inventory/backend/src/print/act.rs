//! The template of an act of the module and its data: the requisites, a table of rows, totals in
//! figures and words, the corresponding accounts and the signatures (the mandatory details of a
//! primary document, ст. 9 ч. 2 Закону № 996-XIV).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::correspondence::Correspondence;
use module_sdk_ledger::print::data::{Frame, Table};
use serde::Serialize;

use super::common::{Approval, source};

const TEMPLATE: &str = include_str!("../../templates/act.typ");

/// The data of `templates/act.typ`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActData<'a> {
    pub frame: Frame,
    pub title: &'static str,
    pub number: &'a str,
    pub date: String,
    pub org: &'a Party,
    pub approval: Option<Approval>,
    /// The requisites: `(label, value)`; a blank value is not printed.
    pub info: Vec<(&'static str, String)>,
    pub opening: String,
    pub lines: Table,
    pub count: usize,
    pub totals: Vec<(&'static str, String)>,
    pub words: String,
    pub accounts: Option<Correspondence>,
    pub comment: &'a str,
    pub signatures: Vec<Value>,
}

impl ActData<'_> {
    /// The source of the form.
    pub fn source(&self, file_name: String) -> Result<PrintSource> {
        source(TEMPLATE, self, file_name)
    }
}
