//! «Звіт про використання сировини замовника» (`consignment.tolling_report_form`), the print form
//! of «Звіт переробника»: the products handed over, the raw materials by norm, used and returned
//! (ЦКУ ст. 840 ч. 1, 2; ст. 9 Закону № 996-XIV). The contract value is our off-balance valuation
//! and is not printed.

use std::collections::BTreeMap;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Col, Table};
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::{Kind, TypedRow};

use crate::documents::codes::TollingReport;
use crate::documents::common::G;
use crate::documents::held_stock::{Held, HeldStock, Owner};
use crate::documents::tolling_report::{
    TollingMaterialLine, TollingReportHeader, TollingReportTables,
};
use crate::print::common::{
    Form, contract_text, counterparty, document, item_text, our_signature, their_signature,
};

/// Code of the form.
pub const TOLLING_REPORT_FORM: &str = "consignment.tolling_report_form";

const TITLE: &str = "Звіт про використання сировини замовника";
const TEMPLATE: &str = include_str!("../../../../templates/tolling_report_form.typ");

/// «Звіт про використання сировини замовника».
pub struct TollingReportForm;

impl PrintForm for TollingReportForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(TOLLING_REPORT_FORM, TITLE)
            .document(TollingReport::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let f = TollingReportHeader::F;
        let mut sections = Vec::new();
        if !doc.rows(TollingReportTables::F.products.name()).is_empty() {
            sections.push((
                "Продукція, передана замовникові".to_string(),
                products(ctx, doc)?,
            ));
        }
        sections.push(("Сировина замовника".to_string(), materials(ctx, doc)?));
        let form = Form {
            title: TITLE.into(),
            parties: vec![
                (
                    "Замовник".into(),
                    counterparty(ctx, doc, doc.header.read(f.counterparty)?)?,
                ),
                ("Переробник".into(), Some(org.clone())),
            ],
            info: vec![(
                "Договір переробки".into(),
                contract_text(ctx, doc.header.read(f.contract)?)?,
            )],
            sections,
            signatures: vec![
                our_signature("Здав (переробник)", &org),
                their_signature("Прийняв (замовник)"),
            ],
            ..Default::default()
        };
        form.source(ctx, doc, TEMPLATE)
    }
}

fn products(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Table> {
    let mut table = Table::new(vec![
        Col::center("№"),
        Col::text("Найменування", 1),
        Col::center("Од. вим."),
        Col::number("Кількість"),
    ]);
    for (i, row) in doc
        .rows(TollingReportTables::F.products.name())
        .iter()
        .enumerate()
    {
        let item = item_text(ctx, row.read(G.item)?)?;
        table.row(vec![
            (i + 1).to_string(),
            item.name,
            item.unit,
            format::qty(row.read_or_default(G.qty)?),
        ]);
    }
    Ok(table)
}

/// The movement of the raw materials of the customer: received under the contract, used and returned
/// by this report, and what is left with the processor after it (022 before the report less its
/// rows, so a draft says the same as the posted report).
fn materials(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Table> {
    let f = TollingMaterialLine::F;
    let h = TollingReportHeader::F;
    let owner = match (
        doc.header.read(h.counterparty)?,
        doc.header.read(h.contract)?,
    ) {
        (Some(counterparty), Some(contract)) => Some(Owner {
            counterparty,
            contract,
        }),
        // a draft without the customer or the contract has no stock to show
        _ => None,
    };
    let reads = ctx.read();
    let mut held = owner.map(|owner| HeldStock::before(&reads, doc, Held::Materials, owner));
    let rows = doc.rows(TollingReportTables::F.materials.name());
    let mut taken: BTreeMap<Id, Qty> = BTreeMap::new();
    for row in rows {
        if let Some(item) = row.read(f.item)? {
            *taken.entry(item.id()).or_insert(Qty::ZERO) +=
                row.read_or_default(f.used_qty)? + row.read_or_default(f.returned_qty)?;
        }
    }

    let mut table = Table::new(vec![
        Col::center("№"),
        Col::text("Найменування", 1),
        Col::center("Од. вим."),
        Col::number("Прийнято за договором"),
        Col::number("За нормою"),
        Col::number("Використано"),
        Col::number("Повернуто"),
        Col::number("Залишок у переробника"),
    ]);
    for (i, row) in rows.iter().enumerate() {
        let id = row.read(f.item)?;
        let item = item_text(ctx, id)?;
        let (received, left) = match (id, held.as_mut()) {
            (Some(id), Some(held)) => (
                format::qty(held.received(&reads, id)?),
                format::qty(held.qty(id)? - taken[&id.id()]),
            ),
            _ => (String::new(), String::new()),
        };
        table.row(vec![
            (i + 1).to_string(),
            item.name,
            item.unit,
            received,
            match row.read(f.qty_by_norm)? {
                Some(norm) => format::qty(norm),
                None => String::new(),
            },
            format::qty(row.read_or_default(f.used_qty)?),
            format::qty(row.read_or_default(f.returned_qty)?),
            left,
        ]);
    }
    Ok(table)
}
