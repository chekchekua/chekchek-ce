//! «Звіт виробництва за зміну / Накладна на передачу готової продукції на склад» is the default
//! form of `production.output`: the division, the shift and the receiving warehouse; the products
//! with their codes, units, quantities, accounting (planned) price and amount; the works and
//! services; the materials written off by the norms (backflush) and the returnable waste; and the
//! signatures «Здав (майстер)», «Прийняв (комірник)», «Контролер ВТК».
//!
//! A report that hands nothing to a warehouse (only works and services) is not a delivery note:
//! it has its own title, no warehouse, no note on the valuation of products, and the signatures of
//! the persons named in the document (ст. 9 ч. 2 Закону № 996-XIV: the content of the operation and
//! the persons responsible for it).
//!
//! A product without a planned cost is received at a zero amount until the closing. The form does
//! not print that zero as the value of the operation (Art. 9 of Law 996-XIV: the measures of the
//! operation must be true). Before the closing, the price and the amount say that the closing makes
//! the valuation; after it, they show the actual cost of the document's batch (its receipt in
//! `stock` with the corrections of the closing).

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kinds::{Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Col, Frame, Signature, Table},
};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::{AnyDocRef, FieldSet, Ref, RegisterRecord};
use serde::Serialize;

use crate::documents::PRODUCTION_OUTPUT;
use crate::documents::production_output::{
    MATERIALS, PRODUCTS, ProductLineDraft, ProductionOutputHeader, SERVICES, WASTE,
};
use crate::domain::calc::allocate;
use crate::print::common::{document, item_text, name, person_sign, shown};

pub const PRODUCTION_REPORT_FORM: &str = "production.report_form";
const TITLE: &str = "Звіт виробництва за зміну (накладна на передачу продукції на склад)";
/// The title of a report without products and returnable waste: nothing goes to a warehouse.
const WORKS_TITLE: &str = "Звіт про виконані роботи (надані послуги)";
const TEMPLATE: &str = include_str!("../../../../templates/production_report.typ");

/// The data of the form (`templates/production_report.typ`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReportFormData<'a> {
    frame: Frame,
    title: &'a str,
    number: &'a str,
    date: String,
    org: Party,
    info: Vec<(&'a str, String)>,
    /// `None` if there are no rows; the section is then not printed.
    products: Option<Table>,
    /// `None` if there are no rows; the section is then not printed.
    services: Option<Table>,
    /// `None` if there are no rows; the section is then not printed.
    materials: Option<Table>,
    /// `None` if there are no rows; the section is then not printed.
    waste: Option<Table>,
    totals: [(&'a str, String); 1],
    words: Option<String>,
    /// Blank for a report without products; the note is then not printed.
    note: String,
    signatures: Vec<Signature>,
}

pub struct ProductionReportForm;

/// The products of the report and what is known of their value.
struct Products {
    /// `None` if there are no rows.
    table: Option<Table>,
    total: Amount,
    /// Some product without a planned cost is shown at the actual cost of the closing.
    at_actual: bool,
    /// Some product without a planned cost waits for the closing.
    pending: bool,
}

impl Products {
    fn of(
        ctx: &PrintCtx<'_>,
        doc: &Document,
        warehouse: Option<Ref<Warehouse>>,
    ) -> Result<Products> {
        let rows = doc.table_draft(PRODUCTS).strict()?;
        let actual = actual_of_unplanned(ctx, doc, &rows, warehouse)?;
        let mut table = Table::new(vec![
            Col::center("№"),
            Col::text("Найменування продукції", 2),
            Col::center("Код"),
            Col::center("Од. вим."),
            Col::number("Кількість"),
            Col::number("Облікова ціна"),
            Col::number("Сума, грн"),
        ])
        .numbers();
        let mut total = Amount::ZERO;
        let (mut at_actual, mut pending) = (false, false);
        for (i, row) in rows.iter().enumerate() {
            let item = item_text(ctx, row.item)?;
            let qty = shown(row.qty);
            let title = if row.by_product == Some(true) {
                format!("{} (супутня продукція)", item.name)
            } else {
                item.name
            };
            let (price, amount) = match actual.get(&i) {
                Some(Some(cost)) => {
                    at_actual = true;
                    total += *cost;
                    // saturate: a zero quantity prints no price
                    let unit = cost.unit_price(qty).unwrap_or(Price::ZERO);
                    (
                        format!("{} (фактична)", format::price(unit)),
                        format::amount(*cost),
                    )
                }
                Some(None) => {
                    pending = true;
                    (
                        "за фактичною".to_string(),
                        "під час закриття місяця".to_string(),
                    )
                }
                None => {
                    let planned = shown(row.planned_amount);
                    total += planned;
                    (
                        format::price(shown(row.planned_price)),
                        format::amount(planned),
                    )
                }
            };
            table.row(vec![
                (i + 1).to_string(),
                title,
                item.code,
                item.unit,
                format::qty(qty),
                price,
                amount,
            ]);
        }
        Ok(Products {
            table: fitted(table, rows.is_empty()),
            total,
            at_actual,
            pending,
        })
    }

    /// How the products are valued; blank without products.
    fn note(&self) -> String {
        if self.table.is_none() {
            return String::new();
        }
        let mut note = String::from(
            "Продукцію оцінено за обліковою (плановою) собівартістю; коригування до фактичної собівартості здійснюється під час закриття місяця (НП(С)БО 9 п. 21)",
        );
        if self.at_actual {
            note.push_str(". Продукцію без планової собівартості оцінено за фактичною собівартістю за даними закриття місяця");
        }
        if self.pending {
            note.push_str(". Продукцію без планової собівартості прийнято в кількості; її фактична собівартість визначається під час закриття місяця");
        }
        note
    }

    /// The total and the total in words; a total that the closing will change has no words.
    fn totals(&self) -> ([(&'static str, String); 1], Option<String>) {
        if self.pending && self.total.is_zero() {
            let value = "визначається під час закриття місяця".to_string();
            return ([("Сума", value)], None);
        }
        let total = format::amount(self.total);
        if self.pending {
            let label = "Усього без продукції, що оцінюється під час закриття місяця";
            return ([(label, total)], None);
        }
        ([("Усього", total)], Some(words::words_uah(self.total)))
    }
}

/// A table at the width of the page; `None` for a table without rows.
fn fitted(mut table: Table, is_empty: bool) -> Option<Table> {
    table.fit_width(data::PORTRAIT_WIDTH_MM);
    (!is_empty).then_some(table)
}

fn services_table(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Option<Table>> {
    let rows = doc.table_draft(SERVICES).strict()?;
    let mut table = Table::new(vec![
        Col::center("№"),
        Col::text("Роботи, послуги", 2),
        Col::center("Код"),
        Col::center("Од. вим."),
        Col::number("Кількість"),
    ]);
    for (i, row) in rows.iter().enumerate() {
        let item = item_text(ctx, row.item)?;
        table.row(vec![
            (i + 1).to_string(),
            item.name,
            item.code,
            item.unit,
            format::qty(shown(row.qty)),
        ]);
    }
    Ok(fitted(table, rows.is_empty()))
}

/// The materials written off by the norms. A posted document is read with the cost of its entries
/// in the rows, a draft with the estimate of its fill.
fn materials_table(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Option<Table>> {
    let rows = doc.table_draft(MATERIALS).strict()?;
    let mut table = Table::new(vec![
        Col::center("№"),
        Col::text("Матеріал", 2),
        Col::center("Од. вим."),
        Col::number("Кількість"),
        Col::number("Сума, грн"),
        Col::text("На продукт", 1),
    ]);
    for (i, row) in rows.iter().enumerate() {
        let item = item_text(ctx, row.item)?;
        table.row(vec![
            (i + 1).to_string(),
            item.name,
            item.unit,
            format::qty(shown(row.qty)),
            format::amount(shown(row.amount_estimate)),
            name(ctx, row.product)?,
        ]);
    }
    Ok(fitted(table, rows.is_empty()))
}

fn waste_table(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Option<Table>> {
    let rows = doc.table_draft(WASTE).strict()?;
    let mut table = Table::new(vec![
        Col::center("№"),
        Col::text("Зворотні відходи", 2),
        Col::center("Од. вим."),
        Col::number("Кількість"),
        Col::number("Ціна можливого використання"),
        Col::number("Сума, грн"),
    ]);
    for (i, row) in rows.iter().enumerate() {
        let item = item_text(ctx, row.item)?;
        table.row(vec![
            (i + 1).to_string(),
            item.name,
            item.unit,
            format::qty(shown(row.qty)),
            format::price(shown(row.price)),
            format::amount(shown(row.amount)),
        ]);
    }
    Ok(fitted(table, rows.is_empty()))
}

impl PrintForm for ProductionReportForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(PRODUCTION_REPORT_FORM, "Звіт виробництва за зміну")
            .document(PRODUCTION_OUTPUT)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = ProductionOutputHeader::read_draft(&doc.header).strict()?;
        let products = Products::of(ctx, doc, h.warehouse)?;
        let (totals, words) = products.totals();
        let text = |v: &Option<String>| shown(v.clone());
        let waste = waste_table(ctx, doc)?;
        let services = services_table(ctx, doc)?;
        let works_only = products.table.is_none() && waste.is_none() && services.is_some();
        let data = ReportFormData {
            frame: Frame::document(ctx, doc, "Звіт виробництва за зміну"),
            title: if works_only { WORKS_TITLE } else { TITLE },
            number: &doc.number,
            date: format::date_long(doc.date),
            org,
            info: vec![
                ("Підрозділ-виробник", name(ctx, h.division)?),
                ("Зміна", text(&h.shift)),
                ("Склад-одержувач", name(ctx, h.warehouse)?),
                (
                    "Виробниче замовлення",
                    match h.order {
                        // saturate: a document without a title (deleted) shows blank
                        Some(o) => ctx.document_title(&o.id())?.unwrap_or_default(),
                        None => String::new(),
                    },
                ),
                ("Об'єкт витрат", name(ctx, h.job_object)?),
                ("Підстава", text(&h.basis)),
            ],
            note: products.note(),
            products: products.table,
            services,
            materials: materials_table(ctx, doc)?,
            waste,
            totals,
            words,
            signatures: signatures(ctx, &h, doc.date, works_only)?,
        };
        data::source(
            TEMPLATE,
            &data,
            data::document_file_name("Звіт виробництва", doc),
        )
    }
}

/// «Здав», «Прийняв» and «Контролер ВТК». Works and services have no storekeeper and no inspector
/// of products, so without a delivery to a warehouse these two sign only when the document names
/// them.
fn signatures(
    ctx: &PrintCtx<'_>,
    header: &<ProductionOutputHeader as FieldSet>::Draft,
    date: Date,
    works_only: bool,
) -> Result<Vec<Signature>> {
    let master = person_sign(ctx, "Здав", "Майстер", header.master, date)?;
    let mut signatures = vec![master];
    if !works_only || header.storekeeper.is_some() {
        let storekeeper = person_sign(ctx, "Прийняв", "Комірник", header.storekeeper, date)?;
        signatures.push(storekeeper);
    }
    if !works_only || header.inspector.is_some() {
        let inspector = person_sign(ctx, "Контролер ВТК", "", header.inspector, date)?;
        signatures.push(inspector);
    }
    Ok(signatures)
}

/// A product in a warehouse: the key of a receipt of the document in `stock`.
type StockKey = (Ref<Item>, Ref<Warehouse>);

/// The valuation, by row index, of the product rows received without a planned cost (not
/// by-products): the actual cost of the row once the closing has corrected the document's batch in
/// `stock`, `None` before that. An item's batch is split between its rows by quantity.
fn actual_of_unplanned(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    products: &[ProductLineDraft],
    warehouse: Option<Ref<Warehouse>>,
) -> Result<BTreeMap<usize, Option<Amount>>> {
    let mut rows: BTreeMap<StockKey, Vec<(usize, Qty)>> = BTreeMap::new();
    let mut out = BTreeMap::new();
    for (i, row) in products.iter().enumerate() {
        if row.by_product == Some(true) || !row.planned_price.is_none_or(|v| v.is_zero()) {
            continue;
        }
        let (Some(item), Some(wh)) = (row.item, warehouse) else {
            continue;
        };
        out.insert(i, None);
        rows.entry((item, wh))
            .or_default()
            .push((i, shown(row.qty)));
    }
    if doc.status != DocStatus::Posted {
        return Ok(out);
    }
    let f = StockRecord::F;
    for ((item, wh), lines) in rows {
        let mut amount = Amount::ZERO;
        let mut corrected = false;
        for m in ctx.movements(
            &MovementQuery::new(StockRecord::CODE, doc.org).filter(
                DimFilter::new()
                    .dim(f.item, &item)
                    .dim(f.warehouse, &wh)
                    .dim(f.batch, &AnyDocRef(doc.id)),
            ),
        )? {
            if m.sign > 0 {
                amount += StockRecord::from_reg_row(&m.row)?.amount;
                corrected |= m.recorder_id != doc.id;
            }
        }
        if !corrected {
            continue;
        }
        let weights: Vec<Exact> = lines.iter().map(|(_, q)| Exact::from(*q)).collect();
        let parts = allocate(amount, &weights).unwrap_or_else(|_| vec![Amount::ZERO; lines.len()]);
        for ((i, _), a) in lines.iter().zip(parts) {
            out.insert(*i, Some(a));
        }
    }
    Ok(out)
}
