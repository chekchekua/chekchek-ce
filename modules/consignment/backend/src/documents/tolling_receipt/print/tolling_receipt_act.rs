//! «Акт приймання сировини замовника» (`consignment.tolling_receipt_act`), the print form of
//! «Прийняття сировини в переробку»: the customer and the processor, the contract, the raw
//! materials at the prices of the contract, «Передав (замовник)» / «Прийняв (переробник)» (ЦКУ
//! ст. 840; ст. 9 Закону № 996-XIV).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Col, Table};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::{Kind, TypedRow};

use crate::documents::codes::TollingReceipt;
use crate::documents::common::G;
use crate::documents::tolling_receipt::{
    TollingReceiptHeader, TollingReceiptLine, TollingReceiptTables,
};
use crate::print::common::{
    Form, contract_text, counterparty, document, item_text, our_signature, their_signature,
};

/// Code of the form.
pub const TOLLING_RECEIPT_ACT: &str = "consignment.tolling_receipt_act";

const TITLE: &str = "Акт приймання сировини замовника";
const TEMPLATE: &str = include_str!("../../../../templates/tolling_receipt_act.typ");

/// «Акт приймання сировини замовника».
pub struct TollingReceiptAct;

impl PrintForm for TollingReceiptAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(TOLLING_RECEIPT_ACT, TITLE)
            .document(TollingReceipt::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let f = TollingReceiptHeader::F;
        let (table, total) = materials(ctx, doc)?;
        let mut info = vec![(
            "Договір переробки".to_string(),
            contract_text(ctx, doc.header.read(f.contract)?)?,
        )];
        if let Some(waybill) = waybill(doc)? {
            info.push(("Накладна замовника".to_string(), waybill));
        }
        let form = Form {
            title: TITLE.into(),
            parties: vec![
                (
                    "Замовник".into(),
                    counterparty(ctx, doc, doc.header.read(f.counterparty)?)?,
                ),
                ("Переробник".into(), Some(org.clone())),
            ],
            info,
            sections: vec![("Прийнята сировина".into(), table)],
            totals: vec![("Разом за цінами договору".into(), format::amount(total))],
            words: words::words_uah(total),
            words_label: "Разом прийнято на суму".into(),
            signatures: vec![
                their_signature("Передав (замовник)"),
                our_signature("Прийняв (переробник)", &org),
            ],
            note: "Сировина лишається власністю замовника".into(),
            ..Default::default()
        };
        form.source(ctx, doc, TEMPLATE)
    }
}

/// «№ 15 від 03.11.2026»: the waybill of the customer, when its number is given.
fn waybill(doc: &Document) -> Result<Option<String>> {
    let f = TollingReceiptHeader::F;
    let Some(number) = doc.header.read(f.customer_waybill_number)? else {
        return Ok(None);
    };
    Ok(Some(match doc.header.read(f.customer_waybill_date)? {
        Some(date) => format!("№ {number} від {}", format::date(date)),
        None => format!("№ {number}"),
    }))
}

/// The raw materials with their contract value, and the total.
fn materials(ctx: &PrintCtx<'_>, doc: &Document) -> Result<(Table, Amount)> {
    let mut table = Table::new(vec![
        Col::center("№"),
        Col::text("Найменування", 1),
        Col::center("Од. вим."),
        Col::number("Кількість"),
        Col::number("Ціна, грн"),
        Col::number("Сума, грн"),
    ]);
    let mut total = Amount::ZERO;
    for (i, row) in doc
        .rows(TollingReceiptTables::F.goods.name())
        .iter()
        .enumerate()
    {
        let item = item_text(ctx, row.read(G.item)?)?;
        let amount = row.read_or_default(TollingReceiptLine::F.amount)?;
        total += amount;
        table.row(vec![
            (i + 1).to_string(),
            item.name,
            item.unit,
            format::qty(row.read_or_default(G.qty)?),
            format::price(row.read_or_default(TollingReceiptLine::F.price)?),
            format::amount(amount),
        ]);
    }
    Ok((table, total))
}
