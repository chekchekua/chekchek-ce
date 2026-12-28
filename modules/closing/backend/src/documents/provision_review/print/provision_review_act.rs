//! «Акт перегляду забезпечень», the default print form of the document `closing.provision_review`:
//! the primary document on whose basis the closing step corrects the provisions (НП(С)БО 11 п. 17).
//!
//! Mandatory details of a primary document (ст. 9 Закону № 996-XIV): the title, number and date,
//! the organization, the basis, the content (every provision with its balance on the date, the
//! amount needed, the difference and its calculation), and the positions and names of the persons
//! who drew it up (the commission) and approved it.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::commission;
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::{
    data,
    data::{Col, Frame, Table},
};
use module_sdk_ledger::typed::FieldSet;
use serde::Serialize;

use crate::documents::PROVISION_REVIEW;
use crate::documents::provision_review::{ReviewHeader, ReviewTables};

/// Code of the form.
pub const REVIEW_PRINT: &str = "closing.provision_review_act";

const TEMPLATE: &str = include_str!("../../../../templates/provision_review.typ");

/// Title of the form.
const TITLE: &str = "Акт перегляду забезпечень";

pub struct ProvisionReviewAct;

/// The data of the form (the keys of `provision_review.typ`).
#[derive(Serialize)]
pub struct ReviewData {
    frame: Frame,
    title: &'static str,
    number: String,
    date: String,
    org: Party,
    /// «Дата балансу», «Підстава»: label and value.
    info: Vec<[String; 2]>,
    provisions: Table,
    note: String,
    signatures: Vec<Value>,
}

fn table(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Table> {
    let chart = ctx.chart()?;
    let mut t = Table::new(vec![
        Col::center("№"),
        Col::text("Забезпечення", 3),
        Col::number("Залишок, грн"),
        Col::number("Потрібно, грн"),
        Col::number("Різниця, грн"),
        Col::text("Розрахунок", 3),
    ])
    .size(80);

    for (i, row) in doc
        .table_draft(ReviewTables::F.provisions)
        .strict()?
        .into_iter()
        .enumerate()
    {
        let difference = match (row.provision_balance, row.required) {
            (Some(balance), Some(required)) => Some(required - balance),
            (None, _) | (_, None) => None,
        };
        let account = match row.provision_account {
            Some(a) => match chart.get(a.code()) {
                Some(account) => format!("{} «{}»", a.code(), account.name),
                None => a.code().to_string(),
            },
            None => String::new(),
        };

        t.row(vec![
            (i + 1).to_string(),
            account,
            amount_or_blank(row.provision_balance),
            amount_or_blank(row.required),
            amount_or_blank(difference),
            // A draft without the calculation prints the cell blank.
            row.note.into_iter().collect(),
        ]);
    }
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok(t)
}

/// The amount of a cell; a draft without it prints the cell blank.
fn amount_or_blank(amount: Option<Amount>) -> String {
    match amount {
        Some(amount) => format::amount(amount),
        None => String::new(),
    }
}

/// Form data.
pub fn review_data(ctx: &PrintCtx<'_>, doc: &Document) -> Result<ReviewData> {
    let org = ctx.organization(&doc.org, doc.date)?;
    let h = ReviewHeader::read_draft(&doc.header).strict()?;
    let commission = doc.table(ReviewTables::F.commission)?;
    let members = commission::members_of(ctx, &commission, doc.date)?;
    let mut signatures = commission::signatures(&members);
    signatures.push(data::head_signature("Затверджую", &org));
    signatures.push(data::accountant_signature("", &org));
    let mut info = vec![["Дата перегляду".to_string(), format::date(doc.date)]];
    if let Some(basis) = h.basis.filter(|b| !b.is_empty()) {
        info.push(["Підстава".to_string(), basis]);
    }
    Ok(ReviewData {
        frame: Frame::document(ctx, doc, TITLE),
        title: TITLE,
        number: doc.number.clone(),
        date: format::date_long(doc.date),
        org,
        info,
        provisions: table(ctx, doc)?,
        // The closing of the month corrects the provisions, not this act.
        note: "Залишок — на дату перегляду, до нарахування за місяць. Забезпечення доводить до потрібної суми закриття місяця (НП(С)БО 11 п. 17).".to_string(),
        signatures,
    })
}

impl PrintForm for ProvisionReviewAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(REVIEW_PRINT, TITLE)
            .document(PROVISION_REVIEW)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "акт перегляду забезпечень друкується з документа «Перегляд забезпечень»",
            ));
        };
        data::source(
            TEMPLATE,
            &review_data(ctx, doc)?,
            data::document_file_name(TITLE, doc),
        )
    }
}
