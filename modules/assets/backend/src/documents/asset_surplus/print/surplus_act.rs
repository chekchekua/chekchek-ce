//! «Акт оприбуткування лишків необоротних активів», the print form of «Оприбуткування лишків
//! необоротних активів» (`assets.surplus`). There is no standard form: the act has the mandatory
//! details of Art. 9 of Law 996-XIV, namely the enterprise, the number and date, the content of the
//! operation (the basis and the count), the objects with their fair value, and the signatures of
//! the commission, the person who receives the assets and the chief accountant.

use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::{
    data,
    data::{Align, Col, Signature, Table},
};
use module_sdk_ledger::typed::FieldSet;
use serde::Serialize;

use crate::documents::SURPLUS;
use crate::documents::asset_surplus::{SurplusHeader, SurplusTables};
use crate::print::common::{
    ASSETS_TYP, ASSETS_TYP_PATH, Approve, Obj, approve, basis_title, commission_signatures,
    expect_document, number_or_blank, printed, printed_text, serial_column, serial_text,
};

/// Code of the form.
pub const ASSET_SURPLUS_ACT: &str = "assets.surplus_act";

const TEMPLATE: &str = include_str!("../../../../templates/surplus_act.typ");
const TITLE: &str = "Акт оприбуткування лишків необоротних активів";

/// «Акт оприбуткування лишків необоротних активів».
pub struct AssetSurplusAct;

/// The data of the form (`surplus_act.typ`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SurplusActData {
    frame: Value,
    org: module_sdk_ledger::Party,
    approve: Approve,
    number: String,
    date: String,
    what: &'static str,
    info: [[String; 2]; 2],
    objects: Table,
    count: usize,
    conclusion: &'static str,
    commission: Vec<Value>,
    signatures: [Value; 2],
    comment: String,
}

fn objects(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Table> {
    let mut table = Table::new(vec![
        Col::fixed("№ з/п", 10, Align::Center),
        Col::text("Найменування об'єкта", 1),
        Col::fixed("Інвентарний номер", 24, Align::Center),
        serial_column(),
        Col::fixed("Рахунок, субрахунок", 20, Align::Center),
        Col::fixed("Справедлива вартість, грн", 32, Align::Right),
    ])
    .size(75)
    .numbers();

    let mut total = Amount::ZERO;
    let rows = doc.table_draft(SurplusTables::F.assets).strict()?;
    for (i, row) in rows.into_iter().enumerate() {
        let amount = printed(row.fair_value);
        total += amount;
        let obj = match row.asset {
            Some(asset) => Some(Obj::load(ctx, &asset.id())?),
            None => None,
        };
        // A draft row without its card yet prints what the count says of the asset.
        let (name, inventory, serial, account) = match obj {
            Some(o) => (o.name, o.inventory, o.serial, o.account),
            None => (
                printed_text(row.found),
                String::new(),
                String::new(),
                String::new(),
            ),
        };
        table.row(vec![
            (i + 1).to_string(),
            name,
            inventory,
            serial_text(&serial),
            account,
            format::amount(amount),
        ]);
    }

    let blank = String::new;
    table.bold_row(vec![
        blank(),
        "Разом".to_string(),
        blank(),
        blank(),
        blank(),
        format::amount(total),
    ]);
    table.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok(table)
}

impl PrintForm for AssetSurplusAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(ASSET_SURPLUS_ACT, TITLE)
            .document(SURPLUS)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = SurplusHeader::read_draft(&doc.header).strict()?;
        let objects = objects(ctx, doc)?;
        let data = SurplusActData {
            frame: data::document_frame(ctx, doc, TITLE),
            approve: approve(&org),
            number: number_or_blank(doc),
            date: format::date_long(doc.date),
            what: "оприбуткування лишків необоротних активів",
            info: [
                ["Підстава".into(), printed_text(h.reason)],
                ["Інвентаризація".into(), basis_title(ctx, doc)?],
            ],
            // The last row is the total.
            count: objects.rows.len().saturating_sub(1),
            objects,
            conclusion: "Об'єкти виявлено інвентаризацією, в обліку їх немає. \
                Їх оприбутковано за справедливою вартістю зі збільшенням доходів майбутніх \
                періодів (Положення про інвентаризацію активів та зобов'язань, наказ Мінфіну \
                від 02.09.2014 № 879, розд. IV п. 4).",
            commission: commission_signatures(),
            signatures: [
                Signature::new("Об'єкти прийняв", "", &SignatoryName::BLANK).to_json(),
                data::accountant_signature("", &org),
            ],
            comment: doc.comment.clone(),
            org,
        };
        Ok(
            data::source(TEMPLATE, &data, data::document_file_name(TITLE, doc))?
                .with_file(ASSETS_TYP_PATH, ASSETS_TYP),
        )
    }
}
