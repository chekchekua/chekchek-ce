//! «Довідка про коригування вартості надходження», the print form of «Коригування надходження»
//! (`trade.purchase_adjustment`): the internal primary document of a change of the price of a
//! receipt. The supplier's document comes first (an additional agreement, an act of adjustment),
//! and the form names it as the basis.
//!
//! Mandatory details (Art. 9 of Law 996-XIV): the title, number and date; the buyer (the
//! organization) and the supplier with their codes; the content of the operation (the receipt, the
//! basis, the goods with their quantities, the prices before and after, the change without VAT, its
//! VAT and total); the amount in words; the positions and names of the responsible persons with
//! places to sign.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Col, Frame, Table},
};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::FieldSet;
use serde::Serialize;

use crate::documents::codes::PURCHASE_ADJUSTMENT;
use crate::documents::purchase_adjustment::{
    PriceChange, PurchaseAdjustmentHeader, PurchaseAdjustmentTables, PurchaseAdjustmentTotals,
};
use crate::print::common::shows_vat;

/// Code of the form.
pub const PURCHASE_ADJUSTMENT_NOTE: &str = "trade.purchase_adjustment_note";

const TEMPLATE: &str = include_str!("../../../../templates/purchase_adjustment_note.typ");

/// «Довідка про коригування вартості надходження».
pub struct PurchaseAdjustmentNote;

/// The data of the form (`templates/purchase_adjustment_note.typ`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NoteData<'a> {
    frame: Frame,
    title: &'static str,
    subtitle: &'static str,
    number: &'a str,
    date: String,
    org: &'a Party,
    counterparty: &'a Party,
    info: Vec<[String; 2]>,
    lines: Table,
    totals: Vec<[String; 2]>,
    words: String,
    signatures: Vec<Value>,
    comment: &'a str,
}

/// Formats an amount; a blank one prints as «0,00».
fn amount_text(v: Option<Amount>) -> String {
    match v {
        Some(a) => format::amount(a),
        None => format::amount(Amount::ZERO),
    }
}

/// Formats a price; a blank one gives an empty cell.
fn price_text(v: Option<Price>) -> String {
    match v {
        Some(p) => format::price(p),
        None => String::new(),
    }
}

impl PrintForm for PurchaseAdjustmentNote {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(
            PURCHASE_ADJUSTMENT_NOTE,
            "Довідка про коригування вартості надходження",
        )
        .document(PURCHASE_ADJUSTMENT)
        .default_form()
        .primary_document()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "«Довідка про коригування вартості надходження» друкується з документа",
            ));
        };
        let f = PurchaseAdjustmentHeader::F;
        let h = PurchaseAdjustmentHeader::read_draft(&doc.header).strict()?;
        let title = "Довідка про коригування вартості надходження";
        let org = ctx.organization(&doc.org, doc.date)?;
        let Some(cp_ref) = h.counterparty else {
            return Err(Error::field(f.counterparty.name(), "Оберіть постачальника"));
        };
        let cp = ctx.party(&cp_ref.id(), doc.date)?;
        let receipt = match h.receipt {
            Some(rc) => crate::print::common::document_reference(ctx, &rc.id())?,
            None => String::new(),
        };
        let basis = match (h.supplier_number, h.supplier_date) {
            (Some(n), Some(d)) if !n.trim().is_empty() => {
                format!("№ {} від {}", n.trim(), format::date(d))
            }
            (Some(n), None) if !n.trim().is_empty() => format!("№ {}", n.trim()),
            _ => "—".to_string(),
        };
        let subtitle = match h.kind {
            _ if h.equivalent_difference == Some(true) => {
                "Різниця курсу еквівалента ціни на дату оплати"
            }
            Some(PriceChange::Increase) => "Збільшення ціни",
            Some(PriceChange::Decrease) | None => "Зменшення ціни (знижка постачальника)",
        };
        // The document of an organization that is not a VAT payer has no VAT to show: the change of
        // the price is the change of the cost of the goods (НП(С)БО 9 п. 9).
        let with_vat = shows_vat(&org);
        let table = goods_table(ctx, doc, with_vat)?;
        let t = PurchaseAdjustmentTotals::read_draft(&doc.totals).strict()?;
        let total = match t.total {
            Some(a) => a,
            None => Amount::ZERO,
        };
        let data = NoteData {
            frame: Frame::document(ctx, doc, title),
            title,
            subtitle,
            number: &doc.number,
            date: format::date_long(doc.date),
            org: &org,
            counterparty: &cp,
            info: vec![
                ["Надходження".to_string(), receipt],
                ["Документ постачальника (підстава)".to_string(), basis],
                [
                    "Норма".to_string(),
                    if with_vat {
                        "НП(С)БО 9 «Запаси», п. 9; ПКУ п. 192.1"
                    } else {
                        "НП(С)БО 9 «Запаси», п. 9"
                    }
                    .to_string(),
                ],
            ],
            lines: table,
            totals: if with_vat {
                vec![
                    ["Зміна без ПДВ".to_string(), amount_text(t.amount)],
                    ["ПДВ".to_string(), amount_text(t.vat)],
                    ["Зміна з ПДВ".to_string(), format::amount(total)],
                ]
            } else {
                vec![["Зміна вартості".to_string(), format::amount(total)]]
            },
            words: words::words_uah(total),
            signatures: vec![
                data::accountant_signature("", &org),
                data::signature(
                    "Відповідальна особа",
                    "",
                    &module_sdk_ledger::kernel::SignatoryName::BLANK,
                ),
            ],
            comment: &doc.comment,
        };
        data::source(TEMPLATE, &data, data::document_file_name(title, doc))
    }
}

/// The goods of the document; the columns of VAT only `with_vat`.
fn goods_table(ctx: &PrintCtx<'_>, doc: &Document, with_vat: bool) -> Result<Table> {
    let mut cols = vec![
        Col::center("№"),
        Col::text("Товар", 3),
        Col::number("Кількість"),
        Col::number("Ціна до"),
        Col::number("Ціна після"),
    ];
    if with_vat {
        cols.push(Col::number("Зміна без ПДВ"));
        cols.push(Col::number("ПДВ"));
        cols.push(Col::number("Зміна з ПДВ"));
    } else {
        cols.push(Col::number("Зміна вартості"));
    }

    let mut table = Table::new(cols);
    let rows = doc
        .table_draft(PurchaseAdjustmentTables::F.goods)
        .strict()?;
    for (i, r) in rows.iter().enumerate() {
        let (name, _) = crate::print::common::item_name_unit(ctx, r.item.map(|it| it.id()))?;
        let mut row = vec![
            (i + 1).to_string(),
            name,
            match r.qty {
                Some(q) => format::qty(q),
                None => String::new(),
            },
            price_text(r.old_price),
            price_text(r.new_price),
        ];

        if with_vat {
            row.push(amount_text(r.amount));
            row.push(amount_text(r.vat));
        }
        row.push(amount_text(r.total));
        table.row(row);
    }

    table.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok(table)
}
