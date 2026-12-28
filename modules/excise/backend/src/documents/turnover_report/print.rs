//! The print form of «Звіт № 1-ОП»: the header by рядки 01–11 and the three sections with the
//! numbers of the графи of the form. The report itself is filed only electronically, so the paper
//! is for checking and for the files of the enterprise.

use module_sdk_ledger::core_catalogs::OrganizationData;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{self, Align, Col, Frame, Table};
use module_sdk_ledger::typed::{Kind, TypedRow};
use serde::Serialize;

use super::model::{ReportHeader, ReportKind, ReportTables, Section, TurnoverReport, TurnoverRow};
use crate::domain::volume::VolumeUnit;
use crate::queries::turnover::tables_of;

/// The code of the form.
pub const TURNOVER_REPORT_FORM: &str = "excise.turnover_report_form";

const TITLE: &str = "Звіт № 1-ОП";
const SUBTITLE: &str = "(місячна) про залишки та обсяги обігу (в тому числі ввезення на митну територію України, вивезення за межі митної території України) спирту етилового, спиртових дистилятів, біоетанолу, алкогольних напоїв, тютюнових виробів, тютюнової сировини (у тому числі ферментованої тютюнової сировини), рідин, що використовуються в електронних сигаретах";
const TEMPLATE: &str = include_str!("../../../templates/turnover_report.typ");

/// What the template prints.
#[derive(Serialize)]
struct FormData {
    frame: Value,
    title: &'static str,
    subtitle: &'static str,
    /// Рядки 01–11: the label and the value.
    info: Vec<Value>,
    turnover: Value,
    parties: Value,
    places: Value,
    signatures: Vec<Value>,
}

/// «Звіт № 1-ОП» on paper.
pub struct TurnoverReportForm;

impl PrintForm for TurnoverReportForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(TURNOVER_REPORT_FORM, TITLE)
            .document(TurnoverReport::CODE)
            .default_form()
            .landscape()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal("звіт № 1-ОП друкується з документа"));
        };
        let party = ctx.organization(&doc.org, doc.date)?;
        let card = ctx.catalog_item_of(Organization::CODE, &doc.org)?;
        let tables = tables_of(doc)?;
        let mut kinds = Vec::new();
        for id in used_kinds(&tables) {
            let card = ctx.catalog_item(&id)?;
            kinds.push((id, card.code, card.name));
        }
        let kinds = Kinds(kinds);

        let mut signatures = vec![data::head_signature("Керівник", &party)];
        if !party.is_entrepreneur() {
            signatures.push(data::signature(
                "Головний бухгалтер",
                "",
                &party.accountant_name,
            ));
        }
        let data = serde_json::to_value(FormData {
            frame: Frame::document(ctx, doc, TITLE).landscape(true).to_json(),
            title: TITLE,
            subtitle: SUBTITLE,
            info: info(doc, &card, &party, &tables)?,
            turnover: turnover(&kinds, &tables).to_json(),
            parties: parties(&kinds, &tables).to_json(),
            places: places(ctx, &kinds, &tables)?.to_json(),
            signatures,
        })?;
        Ok(PrintSource::new(
            TEMPLATE,
            data,
            data::document_file_name(TITLE, doc),
        ))
    }
}

/// The codes and the names of the kinds in the report.
struct Kinds(Vec<(Id, String, String)>);

impl Kinds {
    /// The code and the name of a kind, blank for one that is not there.
    fn of(&self, id: Id) -> (String, String) {
        self.0
            .iter()
            .find(|(kind, _, _)| *kind == id)
            .map(|(_, code, name)| (code.clone(), name.clone()))
            .into_iter()
            .fold((String::new(), String::new()), |_, named| named)
    }
}

fn used_kinds(tables: &ReportTables) -> Vec<Id> {
    let mut ids: Vec<Id> = tables
        .turnover
        .iter()
        .map(|row| row.product_kind.id())
        .chain(tables.parties.iter().map(|row| row.product_kind.id()))
        .chain(tables.places.iter().map(|row| row.product_kind.id()))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// Рядки 01–10 of the header, and рядок 11 in words.
fn info(
    doc: &Document,
    organization: &CatalogItem,
    party: &Party,
    tables: &ReportTables,
) -> Result<Vec<Value>> {
    let f = ReportHeader::F;
    let text = |v: Option<String>| v.into_iter().collect::<String>();
    let kind = doc.header.read(f.report_kind)?;
    let mut lines = vec![
        json!(["01. Тип звіту", kind.map(ReportKind::label)]),
        json!([
            "02. Звітний місяць",
            doc.header.read(f.month)?.map(|month| month.label_ua())
        ]),
    ];
    if kind == Some(ReportKind::Clarifying) {
        let number = doc.header.read(f.clarifying_number)?;
        lines.push(json!([
            "01.4. Порядковий номер уточненого",
            number.map(|n| n.to_string())
        ]));
        lines.push(json!([
            "03. Реєстраційний номер основного звіту",
            text(doc.header.read(f.corrected_number)?)
        ]));
        lines.push(json!([
            "04. Реєстраційний номер попереднього уточненого",
            text(doc.header.read(f.previous_number)?)
        ]));
    }
    let status = if party.is_entrepreneur() {
        "фізична особа — підприємець"
    } else {
        "юридична особа"
    };
    lines.push(json!(["05. Юридичний статус", status]));
    lines.push(json!(["06. Податковий номер", party.code]));
    lines.push(json!(["07. Найменування (ПІБ)", party.full_name]));
    lines.push(json!(["08. Адреса", party.address]));
    let community = organization.data.read(OrganizationData::F.katottg)?;
    lines.push(json!([
        "09. Код території",
        community.map(|code| code.to_string())
    ]));
    let licences: Vec<String> = tables
        .licences
        .iter()
        .filter_map(|l| l.registration_number.clone())
        .collect();
    lines.push(json!(["10. Номер ліцензії", licences.join(", ")]));

    let empty: Vec<&str> = [
        (Section::Turnover, tables.turnover.is_empty()),
        (Section::Parties, tables.parties.is_empty()),
        (Section::Places, tables.places.is_empty()),
    ]
    .into_iter()
    .filter_map(|(section, is_empty)| is_empty.then_some(section.code()))
    .collect();
    if !empty.is_empty() {
        lines.push(json!(["11. Немає даних для розділів", empty.join(", ")]));
    }
    Ok(lines)
}

/// A volume with the decimals of its unit; zero is «0» (Порядок, розд. I п. 7).
fn shown(unit: VolumeUnit, volume: Exact) -> String {
    if volume.is_zero() {
        return "0".into();
    }
    unit.round(volume).decimal().to_string().replace('.', ",")
}

/// Section I.
fn turnover(kinds: &Kinds, tables: &ReportTables) -> Table {
    let number = |title: &str| Col::fixed(title, 14, Align::Right);
    let mut t = Table::new(vec![
        Col::center("1. Код"),
        Col::text("2. Вид продукції / товару", 1),
        Col::center("3. Од."),
        number("4. Залишок на початок"),
        number("5.1. Ввезено"),
        number("5.2. Придбано в Україні"),
        number("7. Поверн. постач."),
        number("8.1. Оптовим"),
        number("8.2. Роздрібним"),
        number("8.3. Іншим"),
        number("8.4. Вивезено"),
        number("9. У власні магазини"),
        number("10. Поверн. в Україні"),
        number("11. Поверн. з вивезеного"),
        number("12. Втрачено"),
        number("13. Залишок на кінець"),
        Col::fixed("14. Примітки", 24, Align::Left),
    ])
    .size(60);
    for row in &tables.turnover {
        let (code, name) = kinds.of(row.product_kind.id());
        let mut cells = vec![code, name, row.unit.label().to_string()];
        cells.extend(volumes(row).map(|v| shown(row.unit, v)));
        cells.push(row.row_note.iter().cloned().collect());
        t.row(cells);
    }
    t
}

/// Графи 4–13 in the order of the form.
fn volumes(row: &TurnoverRow) -> [Exact; 13] {
    [
        row.opening,
        row.imported,
        row.purchased,
        row.supplier_return,
        row.to_wholesale,
        row.to_retail,
        row.to_others,
        row.exported,
        row.own_shops,
        row.returned,
        row.reimported,
        row.lost,
        row.closing,
    ]
}

/// Section II.
fn parties(kinds: &Kinds, tables: &ReportTables) -> Table {
    let mut t = Table::new(vec![
        Col::text("1. Постачальник", 3),
        Col::short("2. Код"),
        Col::text("3. Отримувач", 3),
        Col::short("4. Код"),
        Col::center("5. Код виду"),
        Col::center("6. Од."),
        Col::text("7. Вид продукції / товару", 3),
        Col::number("8. Обсяг"),
        Col::text("9. Примітки", 2),
    ])
    .size(70);
    let text = |v: &Option<String>| v.iter().cloned().collect::<String>();
    for row in &tables.parties {
        let (code, name) = kinds.of(row.product_kind.id());
        t.row(vec![
            text(&row.supplier_name),
            text(&row.supplier_code),
            text(&row.recipient_name),
            text(&row.recipient_code),
            code,
            row.unit.label().to_string(),
            name,
            shown(row.unit, row.volume),
            text(&row.row_note),
        ]);
    }
    t
}

/// Section III.
fn places(ctx: &PrintCtx<'_>, kinds: &Kinds, tables: &ReportTables) -> Result<Table> {
    let mut t = Table::new(vec![
        Col::short("1. Номер місця зберігання"),
        Col::text("Склад", 2),
        Col::center("3. Код виду"),
        Col::center("4. Од."),
        Col::text("5. Вид продукції / товару", 3),
        Col::number("6. Обсяг"),
    ])
    .size(70);
    for row in &tables.places {
        let (code, name) = kinds.of(row.product_kind.id());
        t.row(vec![
            row.place_number.iter().cloned().collect(),
            ctx.catalog_item(&row.warehouse.id())?.name,
            code,
            row.unit.label().to_string(),
            name,
            shown(row.unit, row.volume),
        ]);
    }
    Ok(t)
}
