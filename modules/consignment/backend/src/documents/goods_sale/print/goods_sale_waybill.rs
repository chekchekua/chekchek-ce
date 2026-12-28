//! «Видаткова накладна» (`consignment.goods_sale_waybill`), the print form of «Продаж товарів
//! комітента»: we sell in our own name (ЦКУ ст. 1016), so the seller is our organization and the
//! committent is not named; the goods at the prices of the sale with VAT, the total in words,
//! «Відпустив» / «Отримав» (ст. 9 Закону № 996-XIV).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::{Kind, TypedRow};

use crate::documents::codes::GoodsSale;
use crate::documents::goods_sale::{
    GoodsSaleHeader, GoodsSaleLine, GoodsSaleTables, GoodsSaleTotals,
};
use crate::documents::lines::{Priced, goods_table};
use crate::print::common::{
    Form, contract_text, counterparty, document, our_signature, their_signature,
};

/// Code of the form.
pub const GOODS_SALE_WAYBILL: &str = "consignment.goods_sale_waybill";

const TITLE: &str = "Видаткова накладна";
const TEMPLATE: &str = include_str!("../../../../templates/goods_sale_waybill.typ");

/// «Видаткова накладна» of goods on commission.
pub struct GoodsSaleWaybill;

impl PrintForm for GoodsSaleWaybill {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(GOODS_SALE_WAYBILL, TITLE)
            .document(GoodsSale::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let (f, t, line) = (GoodsSaleHeader::F, GoodsSaleTotals::F, GoodsSaleLine::F);
        let total = doc.totals.read_or_default(t.total)?;
        let vat = doc.totals.read_or_default(t.vat)?;
        let with_vat = ctx.is_vat_payer(&doc.org, doc.date)?;
        let table = goods_table(
            ctx,
            doc,
            GoodsSaleTables::F.goods,
            Priced::contract(line.price.any(), with_vat),
        )?;

        let mut totals = vec![("Разом".to_string(), format::amount(total))];
        if with_vat {
            totals.push(("у т. ч. ПДВ".to_string(), format::amount(vat)));
        }

        let form = Form {
            title: TITLE.into(),
            parties: vec![
                ("Продавець".into(), Some(org.clone())),
                (
                    "Покупець".into(),
                    counterparty(ctx, doc, doc.header.read(f.counterparty)?)?,
                ),
            ],
            info: vec![(
                "Договір".into(),
                contract_text(ctx, doc.header.read(f.contract)?)?,
            )],
            sections: vec![(String::new(), table)],
            totals,
            words: words::words_uah(total),
            vat_words: if with_vat {
                words::vat_words_uah(vat)
            } else {
                String::new()
            },
            signatures: vec![our_signature("Відпустив", &org), their_signature("Отримав")],
            ..Default::default()
        };
        form.source(ctx, doc, TEMPLATE)
    }
}
