//! «Акт приймання товарів на комісію» (`consignment.goods_receipt_act`), the print form of
//! «Прийняття товарів на комісію»: the committent and the commission agent, the contract, the goods
//! at the prices of the contract, «Передав (комітент)» / «Прийняв (комісіонер)» (ЦКУ ст. 1011; ст. 9
//! Закону № 996-XIV).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::{Kind, TypedRow};

use crate::documents::codes::GoodsReceipt;
use crate::documents::goods_receipt::{
    GoodsReceiptHeader, GoodsReceiptLine, GoodsReceiptTables, GoodsReceiptTotals,
};
use crate::documents::lines::{Priced, goods_table};
use crate::print::common::{
    Form, contract_text, counterparty, document, our_signature, their_signature,
};

/// Code of the form.
pub const GOODS_RECEIPT_ACT: &str = "consignment.goods_receipt_act";

const TITLE: &str = "Акт приймання товарів на комісію";
const TEMPLATE: &str = include_str!("../../../../templates/goods_receipt_act.typ");

/// «Акт приймання товарів на комісію».
pub struct GoodsReceiptAct;

impl PrintForm for GoodsReceiptAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(GOODS_RECEIPT_ACT, TITLE)
            .document(GoodsReceipt::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let (f, t) = (GoodsReceiptHeader::F, GoodsReceiptTotals::F);
        let total = doc.totals.read_or_default(t.total)?;
        let vat = doc.totals.read_or_default(t.vat)?;
        let table = goods_table(
            ctx,
            doc,
            GoodsReceiptTables::F.goods,
            Priced::contract(GoodsReceiptLine::F.price.any(), !vat.is_zero()),
        )?;

        let mut info = vec![(
            "Договір комісії".to_string(),
            contract_text(ctx, doc.header.read(f.contract)?)?,
        )];
        if let Some(number) = doc.header.read(f.waybill_number)? {
            info.push((
                "Накладна комітента".to_string(),
                match doc.header.read(f.waybill_date)? {
                    Some(date) => format!("№ {number} від {}", format::date(date)),
                    None => format!("№ {number}"),
                },
            ));
        }

        let mut totals = vec![("Разом за цінами договору".into(), format::amount(total))];
        if !vat.is_zero() {
            totals.push(("у т. ч. ПДВ".into(), format::amount(vat)));
        }

        let form = Form {
            title: TITLE.into(),
            parties: vec![
                (
                    "Комітент".into(),
                    counterparty(ctx, doc, doc.header.read(f.counterparty)?)?,
                ),
                ("Комісіонер".into(), Some(org.clone())),
            ],
            info,
            sections: vec![("Прийняті товари".into(), table)],
            totals,
            words: words::words_uah(total),
            words_label: "Разом прийнято на суму".into(),
            signatures: vec![
                their_signature("Передав (комітент)"),
                our_signature("Прийняв (комісіонер)", &org),
            ],
            note: "Товари лишаються власністю комітента до продажу покупцеві".into(),
            ..Default::default()
        };
        form.source(ctx, doc, TEMPLATE)
    }
}
