//! «Накладна на внутрішнє переміщення необоротних активів», the print form of «Переміщення
//! необоротних активів» (`assets.transfer`). The sample is the act ОЗ-1, which was also the form of
//! an internal transfer (наказ Мінстату від 29.12.1995 № 352, lost force by наказ Держстату від
//! 22.10.2021 № 266), so the form keeps the mandatory details of Art. 9 of Law 996-XIV: the title,
//! number and date, the enterprise, the content and the extent of the operation (the objects with
//! their inventory numbers and values, where they were and where they go), and the positions, names
//! and signatures of the persons who authorized, handed over and received them.

use module_sdk_ledger::kinds::Employee;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::{
    data,
    data::{Align, Col, PersonLine, Signature, Table},
};
use module_sdk_ledger::typed::{FieldSet, Ref};
use serde::Serialize;

use crate::documents::TRANSFER;
use crate::documents::asset_transfer::{TransferHeader, TransferTables};
use crate::documents::common::display_bound;
use crate::print::common::{
    ASSETS_TYP, ASSETS_TYP_PATH, Obj, expect_document, number_or_blank, printed_text,
};
use crate::queries::location::{Location, location};
use crate::queries::state;

/// Code of the form.
pub const ASSET_TRANSFER_WAYBILL: &str = "assets.transfer_waybill";

const TEMPLATE: &str = include_str!("../../../../templates/transfer_waybill.typ");
const TITLE: &str = "Накладна на внутрішнє переміщення необоротних активів";

/// «Накладна на внутрішнє переміщення необоротних активів».
pub struct AssetTransferWaybill;

/// The data of the form (`transfer_waybill.typ`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WaybillData {
    frame: Value,
    org: module_sdk_ledger::Party,
    title: &'static str,
    number: String,
    date: String,
    info: [[String; 2]; 3],
    objects: Table,
    count: usize,
    signatures: Vec<Value>,
    comment: String,
}

/// The objects of the document and the only person who hands all of them over.
struct Moved {
    table: Table,
    /// The responsible person before the document; `None` if there is none or they differ.
    giver: Option<Ref<Employee>>,
}

impl Moved {
    fn of(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Moved> {
        let mut table = Table::new(vec![
            Col::fixed("№ з/п", 9, Align::Center),
            Col::text("Найменування об'єкта", 1),
            Col::fixed("Інвентарний номер", 20, Align::Center),
            Col::fixed("Первісна вартість, грн", 24, Align::Right),
            Col::fixed("Залишкова вартість, грн", 24, Align::Right),
            Col::text("Звідки (підрозділ, відповідальна особа)", 1),
        ])
        .size(75)
        .numbers();
        let at = display_bound(doc);
        let mut givers = Vec::new();
        let rows = doc.table_draft(TransferTables::F.assets).strict()?;
        for (i, asset) in rows.into_iter().filter_map(|r| r.asset).enumerate() {
            let obj = Obj::load(ctx, &asset.id())?;
            let [cost, book] = match &obj.card {
                Some(card) => {
                    let b = state::balances(ctx, &doc.org, card, at)?;
                    [format::amount(b.cost), format::amount(b.book_value())]
                }
                None => [String::new(), String::new()],
            };
            let from = location(ctx, &doc.org, asset, at)?;
            givers.push(from.responsible);
            table.row(vec![
                (i + 1).to_string(),
                obj.name,
                obj.inventory,
                cost,
                book,
                place_text(ctx, &from, doc.date)?,
            ]);
        }
        table.fit_width(data::PORTRAIT_WIDTH_MM);

        let first = givers.first().copied().flatten();
        Ok(Moved {
            table,
            giver: first.filter(|p| givers.iter().all(|g| *g == Some(*p))),
        })
    }
}

/// «Цех № 1, Петро КОВАЛЕНКО»; a dash for an asset with no place yet.
fn place_text(ctx: &PrintCtx<'_>, place: &Location, on: Date) -> Result<String> {
    let person = module_sdk_ledger::people::signatory_of(ctx, place.responsible, on)?;
    let parts: Vec<String> = [
        place.division_name(ctx)?,
        PersonLine::of(person.as_ref()).to_string(),
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect();
    Ok(if parts.is_empty() {
        "—".to_string()
    } else {
        parts.join(", ")
    })
}

impl PrintForm for AssetTransferWaybill {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(ASSET_TRANSFER_WAYBILL, TITLE)
            .document(TRANSFER)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = TransferHeader::read_draft(&doc.header).strict()?;
        let to = TransferHeader::place_of(doc)?;
        let moved = Moved::of(ctx, doc)?;

        let person = |who| module_sdk_ledger::people::signatory_of(ctx, who, doc.date);
        let giver = person(moved.giver)?;
        // The same person keeps the assets when only the division changes.
        let receiver = person(to.responsible.or(moved.giver))?;
        let unchanged = |s: String| {
            if s.is_empty() {
                "не змінюється".to_string()
            } else {
                s
            }
        };
        let data = WaybillData {
            frame: data::document_frame(ctx, doc, TITLE),
            title: TITLE,
            number: number_or_blank(doc),
            date: format::date_long(doc.date),
            info: [
                ["Новий підрозділ".into(), unchanged(to.division_name(ctx)?)],
                [
                    "Нова матеріально відповідальна особа".into(),
                    match to.responsible {
                        Some(_) => PersonLine::of(receiver.as_ref()).to_string(),
                        None => unchanged(String::new()),
                    },
                ],
                ["Підстава".into(), printed_text(h.reason)],
            ],
            count: moved.table.rows.len(),
            objects: moved.table,
            signatures: vec![
                data::head_signature("Переміщення дозволив", &org),
                Signature::of("Здав", giver.as_ref()).to_json(),
                Signature::of("Прийняв", receiver.as_ref()).to_json(),
                data::accountant_signature("", &org),
            ],
            comment: doc.comment.clone(),
            org,
        };
        Ok(data::source(
            TEMPLATE,
            &data,
            data::document_file_name("Переміщення необоротних активів", doc),
        )?
        .with_file(ASSETS_TYP_PATH, ASSETS_TYP))
    }
}
