//! «Інвентаризаційний опис необоротних активів», the default print form of «Інвентаризація
//! необоротних активів» (`assets.count`). The content follows «Положення про інвентаризацію активів
//! та зобов'язань» (наказ Мінфіну від 02.09.2014 № 879): розд. III п. 1.3 (the name, the inventory
//! and the factory number, the initial cost, the wear, the useful life of a fixed asset), п. 2.2
//! (the same of an intangible asset with the date of the commissioning), розд. II п. 16 (the number
//! of the assets of the list in words), п. 18 (the receipt of the materially responsible person and
//! the signatures of the commission), п. 19 (the check of the accountant).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    commission,
    count_receipt::{self, CountReceipt},
    data,
    data::{Align, Col, PersonLine, Signature, Table},
    format, words,
};
use module_sdk_ledger::typed::FieldSet;
use serde::Serialize;

use super::rows::{CountedAsset, Found, counted_assets, found_assets};
use crate::documents::COUNT;
use crate::documents::asset_count::{CountHeader, CountResult, CountTables};
use crate::print::common::{
    ASSETS_TYP, ASSETS_TYP_PATH, expect_document, number_or_blank, printed_text, serial_column,
    serial_text,
};
use crate::queries::location::Location;

/// Code of the form.
pub const ASSET_COUNT_LIST: &str = "assets.count_list";

const TEMPLATE: &str = include_str!("../../../../templates/count_list.typ");
const TITLE: &str = "Інвентаризаційний опис необоротних активів";

/// «Інвентаризаційний опис необоротних активів».
pub struct AssetCountList;

/// The data of the form (`count_list.typ`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ListData {
    frame: Value,
    org: module_sdk_ledger::Party,
    title: &'static str,
    number: String,
    date: String,
    info: [[String; 2]; 3],
    receipt_before: &'static str,
    objects: Table,
    surpluses_title: &'static str,
    surpluses: Option<Table>,
    total: String,
    commission: Vec<Value>,
    receipts_after: Vec<CountReceipt>,
    responsible: Vec<Value>,
    checked: &'static str,
    accounting: Vec<Value>,
    comment: String,
}

fn assets_table(rows: &[CountedAsset]) -> Table {
    let mut table = Table::new(vec![
        Col::fixed("№ з/п", 9, Align::Center),
        Col::text("Найменування об'єкта", 1),
        Col::fixed("Інвентарний номер", 22, Align::Center),
        serial_column(),
        Col::fixed("Введено в експлуатацію", 22, Align::Center),
        Col::fixed("Строк корисного використання, міс.", 22, Align::Center),
        Col::fixed("Первісна (переоцінена) вартість, грн", 27, Align::Right),
        Col::fixed("Сума зносу, грн", 25, Align::Right),
        Col::fixed("Фактична наявність, шт.", 20, Align::Center),
        Col::text("Стан, примітка", 1),
    ])
    .size(75)
    .numbers();
    for (i, r) in rows.iter().enumerate() {
        table.row(vec![
            (i + 1).to_string(),
            r.obj.name.clone(),
            r.obj.inventory.clone(),
            serial_text(&r.obj.serial),
            r.commissioned.clone(),
            r.life.clone(),
            format::amount(r.book.cost),
            format::amount(r.book.accumulated),
            match r.result {
                Some(CountResult::Present) => "1".to_string(),
                Some(CountResult::Shortage) => "0".to_string(),
                // Not checked yet: the commission fills it in by hand.
                None => String::new(),
            },
            r.note.clone(),
        ]);
    }
    table.fit_width(data::LANDSCAPE_WIDTH_MM);
    table
}

fn surpluses_table(found: &[Found]) -> Option<Table> {
    if found.is_empty() {
        return None;
    }
    let mut table = Table::new(vec![
        Col::fixed("№ з/п", 9, Align::Center),
        Col::text("Найменування об'єкта", 1),
        Col::text("Заводський номер, ознаки", 1),
        Col::fixed("Справедлива вартість, грн", 32, Align::Right),
    ])
    .size(75)
    .numbers();
    for (i, r) in found.iter().enumerate() {
        table.row(vec![
            (i + 1).to_string(),
            r.name.clone(),
            r.description.clone(),
            format::amount(r.fair_value),
        ]);
    }
    table.fit_width(data::LANDSCAPE_WIDTH_MM);
    Some(table)
}

/// «3 (три)».
fn in_words(n: u64) -> String {
    let words = words::number_in_words(n, words::Gender::Masculine);
    format!("{n} ({words})")
}

impl PrintForm for AssetCountList {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(ASSET_COUNT_LIST, TITLE)
            .document(COUNT)
            .default_form()
            .landscape()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = CountHeader::read_draft(&doc.header).strict()?;
        let responsible = module_sdk_ledger::people::signatory_of(ctx, h.responsible, doc.date)?;
        let members =
            commission::members_of(ctx, &doc.table(CountTables::F.commission)?, doc.date)?;
        let rows = counted_assets(ctx, doc)?;
        let place = Location {
            division: h.division,
            responsible: None,
        };

        let reason = printed_text(h.reason);
        let receipts_after = count_receipt::after_count(ctx, h.responsible, &reason, doc.date)?;

        let data = ListData {
            frame: data::Frame::document(ctx, doc, TITLE)
                .landscape(true)
                .to_json(),
            title: TITLE,
            number: number_or_blank(doc),
            date: format::date_long(doc.date),
            info: [
                ["Підрозділ".into(), place.division_name(ctx)?],
                [
                    "Матеріально відповідальна особа".into(),
                    PersonLine::of(responsible.as_ref()).to_string(),
                ],
                ["Підстава".into(), reason],
            ],
            receipt_before: "Розписка: до початку інвентаризації всі документи на необоротні \
                активи здано до бухгалтерської служби; активи, що надійшли під мою \
                відповідальність, оприбутковано, а ті, що вибули, списано.",
            objects: assets_table(&rows),
            surpluses_title: "Виявлено активи, яких немає в обліку",
            surpluses: surpluses_table(&found_assets(doc)?),
            total: format!(
                "Кількість порядкових номерів за описом: {}",
                in_words(rows.iter().map(|_| 1).sum())
            ),
            commission: commission::signatures(&members),
            receipts_after,
            responsible: vec![
                Signature::of("Матеріально відповідальна особа", responsible.as_ref()).to_json(),
            ],
            checked: "Ціни, таксування та підрахунки перевірив:",
            accounting: vec![data::accountant_signature("", &org)],
            comment: doc.comment.clone(),
            org,
        };

        Ok(
            data::source(TEMPLATE, &data, data::document_file_name(TITLE, doc))?
                .with_file(ASSETS_TYP_PATH, ASSETS_TYP),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rows_are_counted_in_words() {
        assert_eq!(in_words(3), "3 (три)");
    }
}
