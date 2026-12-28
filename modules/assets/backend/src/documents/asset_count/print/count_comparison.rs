//! «Звіряльна відомість необоротних активів», the second print form of «Інвентаризація необоротних
//! активів» (`assets.count`): the accounting department lists only the differences between the books
//! and the list of the commission, the shortages at their value on the books (Положення про
//! інвентаризацію активів та зобов'язань, наказ Мінфіну від 02.09.2014 № 879, розд. II п. 20) and the
//! surpluses at their fair value (розд. III п. 2.3).

use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Align, Col, PersonLine, Signature, Table},
    format,
};
use module_sdk_ledger::typed::FieldSet;
use serde::Serialize;

use super::rows::{CountedAsset, Found, counted_assets, found_assets};
use crate::documents::COUNT;
use crate::documents::asset_count::{CountHeader, CountResult};
use crate::print::common::{ASSETS_TYP, ASSETS_TYP_PATH, expect_document, number_or_blank};

/// Code of the form.
pub const ASSET_COUNT_COMPARISON: &str = "assets.count_comparison";

const TEMPLATE: &str = include_str!("../../../../templates/count_comparison.typ");
const TITLE: &str = "Звіряльна відомість необоротних активів";

/// «Звіряльна відомість необоротних активів».
pub struct AssetCountComparison;

/// The data of the form (`count_comparison.typ`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ComparisonData {
    frame: Value,
    org: module_sdk_ledger::Party,
    title: &'static str,
    number: String,
    date: String,
    info: [[String; 2]; 2],
    differences: Option<Table>,
    no_differences: &'static str,
    unchecked: String,
    signatures: Vec<Value>,
    comment: String,
}

fn differences(rows: &[CountedAsset], found: &[Found]) -> Option<Table> {
    let mut table = Table::new(vec![
        Col::fixed("№ з/п", 9, Align::Center),
        Col::fixed("№ за описом", 14, Align::Center),
        Col::text("Найменування об'єкта", 1),
        Col::fixed("Інвентарний номер", 24, Align::Center),
        Col::fixed("Первісна (переоцінена) вартість, грн", 30, Align::Right),
        Col::fixed("Сума зносу, грн", 28, Align::Right),
        Col::fixed("Нестача: залишкова вартість, грн", 32, Align::Right),
        Col::fixed("Лишок: справедлива вартість, грн", 32, Align::Right),
    ])
    .size(75)
    .numbers();

    let (mut shortage, mut surplus) = (Amount::ZERO, Amount::ZERO);
    let mut n = 0;
    for (i, r) in rows.iter().enumerate() {
        if r.result != Some(CountResult::Shortage) {
            continue;
        }
        n += 1;
        shortage += r.book.residual;
        table.row(vec![
            n.to_string(),
            (i + 1).to_string(),
            r.obj.name.clone(),
            r.obj.inventory.clone(),
            format::amount(r.book.cost),
            format::amount(r.book.accumulated),
            format::amount(r.book.residual),
            String::new(),
        ]);
    }
    for r in found {
        n += 1;
        surplus += r.fair_value;
        table.row(vec![
            n.to_string(),
            "—".to_string(),
            r.name.clone(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            format::amount(r.fair_value),
        ]);
    }
    if n == 0 {
        return None;
    }

    let blank = String::new;
    table.bold_row(vec![
        blank(),
        blank(),
        "Разом".to_string(),
        blank(),
        blank(),
        blank(),
        format::amount(shortage),
        format::amount(surplus),
    ]);
    table.fit_width(data::LANDSCAPE_WIDTH_MM);
    Some(table)
}

/// The numbers of the rows the commission has not checked: they are not compared.
fn unchecked(rows: &[CountedAsset]) -> String {
    let numbers: Vec<String> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.result.is_none())
        .map(|(i, _)| (i + 1).to_string())
        .collect();
    if numbers.is_empty() {
        String::new()
    } else {
        format!(
            "Не заповнено результат перевірки в рядках опису № {}: їх до відомості не включено.",
            numbers.join(", ")
        )
    }
}

impl PrintForm for AssetCountComparison {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(ASSET_COUNT_COMPARISON, TITLE)
            .document(COUNT)
            .landscape()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = CountHeader::read_draft(&doc.header).strict()?;
        let responsible = module_sdk_ledger::people::signatory_of(ctx, h.responsible, doc.date)?;
        let rows = counted_assets(ctx, doc)?;

        let data = ComparisonData {
            frame: data::Frame::document(ctx, doc, TITLE)
                .landscape(true)
                .to_json(),
            title: TITLE,
            number: number_or_blank(doc),
            date: format::date_long(doc.date),
            info: [
                [
                    "Матеріально відповідальна особа".into(),
                    PersonLine::of(responsible.as_ref()).to_string(),
                ],
                [
                    "Інвентаризаційний опис".into(),
                    format!("№ {} від {}", number_or_blank(doc), format::date(doc.date)),
                ],
            ],
            differences: differences(&rows, &found_assets(doc)?),
            no_differences: "Розбіжностей між фактичною наявністю активів і даними \
                бухгалтерського обліку не виявлено.",
            unchecked: unchecked(&rows),
            signatures: vec![
                Signature::new("Відомість склав", "Бухгалтер", &SignatoryName::BLANK).to_json(),
                data::accountant_signature("Перевірив", &org),
                Signature::of("Матеріально відповідальна особа", responsible.as_ref())
                    .with_note("З результатами інвентаризації ознайомлений(а)")
                    .to_json(),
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
