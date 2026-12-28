//! The cells of the tax invoice and the adjustment (J1201016, J1201216 and their F… forms): the
//! cells the program fills, named as on the printed copy, and the cells it leaves empty, each group
//! with its reason.
//!
//! The names come from the layouts of the printed copies ([`Layout`]), which repeat the forms of
//! наказ Мінфіну № 1307 element by element, so the file, the print and «Показники» name a cell
//! alike.

use module_sdk_ledger::xml::{FieldSpec, FieldType, FormPackage, TableSpec};

use crate::invoices::documents::tax_adjustment::print::vat_adjustment;
use crate::invoices::documents::tax_invoice::print::tax_invoice;
use crate::invoices::print::blank::Layout;

/// Header details every form has: `regforms` names them.
const REQUISITES: &[&str] = &["HFILL", "HBOS", "HKBOS"];

/// Cells left empty for one reason: the tags and the reason.
type LeftEmpty = (&'static [&'static str], &'static str);

/// Cells empty in both forms, because the program does not keep what they show.
const NOT_KEPT: &[LeftEmpty] = &[
    (
        &["R001G3"],
        "ознаки форвардного контракту в договорі програми немає",
    ),
    (
        &["RXXXXG322"],
        "ознаки власної сільськогосподарської продукції (пп. 14.1.33¹ ПКУ) в обліку немає",
    ),
];

const NO_RETURNABLE_PACKAGING: LeftEmpty =
    (&["R02G11"], "зворотної (заставної) тари програма не веде");

/// The tax invoice with every cell the program knows about.
pub(super) fn of_invoice(package: FormPackage) -> FormPackage {
    let left_empty = [NOT_KEPT, &[NO_RETURNABLE_PACKAGING]].concat();
    with_cells(package, &tax_invoice::LAYOUT, &left_empty)
}

/// The adjustment with every cell the program knows about.
pub(super) fn of_adjustment(package: FormPackage) -> FormPackage {
    with_cells(package, &vat_adjustment::LAYOUT, NOT_KEPT)
}

fn with_cells(package: FormPackage, layout: &Layout, left_empty: &[LeftEmpty]) -> FormPackage {
    let code = package.code.clone();
    let filled = |tag: &str| !left_empty.iter().any(|(tags, _)| tags.contains(&tag));

    let header = layout
        .cells
        .iter()
        .filter(|cell| filled(cell.tag) && !REQUISITES.contains(&cell.tag))
        .map(|cell| FieldSpec::new(cell.tag, header_line(cell.tag), cell.label));
    let section_a = layout
        .section_a
        .iter()
        .filter(|row| filled(row.tag))
        .map(|row| FieldSpec::new(row.tag, row.no, row.label));
    let section_b = layout
        .graphs
        .iter()
        .filter(|graph| filled(graph.tag))
        .fold(TableSpec::new("Б", "Розділ Б"), |table, graph| {
            table.column(column(graph.tag, graph.no))
        });

    let package = package
        .fields_from(&code, header)
        .fields_from(&code, section_a)
        .table_of(&code, section_b);
    left_empty.iter().fold(package, |package, (tags, reason)| {
        package.leaves_empty(&code, tags, reason)
    })
}

/// The place of a cell outside the sections А and Б: the head, or the information field about the
/// correct invoice under section Б (type of the reason 20).
fn header_line(tag: &str) -> &'static str {
    if tag.starts_with("R0301G") || tag.starts_with("R0302G") {
        "Причина 20"
    } else {
        "Заголовок"
    }
}

// The XSD gives a quantity, a price and the VAT of a row no exact type.
const QUANTITY: Option<FieldType> = decimals(0, 12);
const PRICE: Option<FieldType> = decimals(2, 12);
const VAT_OF_ROW: Option<FieldType> = decimals(2, 6);

/// The columns of section Б: tag, name, exact type; one table for both forms.
const COLUMNS: &[(&str, &str, Option<FieldType>)] = &[
    (
        "RXXXXG001",
        "№ з/п рядка податкової накладної, що коригується",
        None,
    ),
    ("RXXXXG21", "Причина коригування: код причини", None),
    (
        "RXXXXG22",
        "Причина коригування: № з/п групи коригування",
        None,
    ),
    (
        "RXXXXG3S",
        "Опис (номенклатура) товарів / послуг продавця",
        None,
    ),
    ("RXXXXG4", "Код товару згідно з УКТ ЗЕД", None),
    ("RXXXXG32", "Ознака товару: імпорт", None),
    (
        "RXXXXG33",
        "Код послуги згідно з Державним класифікатором продукції та послуг",
        None,
    ),
    (
        "RXXXXG4S",
        "Одиниця виміру: умовне позначення (українське)",
        None,
    ),
    ("RXXXXG105_2S", "Одиниця виміру: код", None),
    ("RXXXXG5", "Кількість (об'єм, обсяг)", QUANTITY),
    ("RXXXXG6", "Ціна без ПДВ", PRICE),
    ("RXXXXG7", "Коригування вартості: ціна", PRICE),
    ("RXXXXG8", "Коригування вартості: кількість", QUANTITY),
    ("RXXXXG008", "Код ставки", None),
    ("RXXXXG009", "Код пільги", None),
    (
        "RXXXXG010",
        "Обсяги постачання (база оподаткування) без урахування ПДВ",
        None,
    ),
    ("RXXXXG11_10", "Сума ПДВ рядка", VAT_OF_ROW),
];

const fn decimals(min_scale: u32, max_scale: u32) -> Option<FieldType> {
    Some(FieldType::Decimal {
        min_scale,
        max_scale,
    })
}

/// A graph of the layout as a column of section Б. A graph missing from [`COLUMNS`] has no name,
/// and that is a problem of the package (`package_matches_the_schema`).
fn column(tag: &str, graph: &str) -> FieldSpec {
    let Some((_, label, exact)) = COLUMNS.iter().find(|(known, _, _)| *known == tag) else {
        return FieldSpec::column(tag, graph, "");
    };
    let column = FieldSpec::column(tag, graph, label);

    match exact {
        Some(exact) => column.ty(*exact),
        None => column,
    }
}
