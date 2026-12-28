//! «Акт повернення товарів комітентові» (`consignment.goods_return_act`), the print form of
//! «Повернення товарів комітентові»: the commission agent and the committent, the contract, the
//! goods at the prices they were taken for, «Повернув (комісіонер)» / «Прийняв (комітент)» (ст. 9
//! Закону № 996-XIV).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::{Kind, TypedRow};

use crate::documents::codes::GoodsReturn;
use crate::documents::common::A;
use crate::documents::goods_return::{GoodsReturnHeader, GoodsReturnTables, GoodsReturnTotals};
use crate::documents::lines::{Priced, goods_table};
use crate::print::common::{
    Form, contract_text, counterparty, document, our_signature, their_signature,
};

/// Code of the form.
pub const GOODS_RETURN_ACT: &str = "consignment.goods_return_act";

const TITLE: &str = "Акт повернення товарів комітентові";
const TEMPLATE: &str = include_str!("../../../../templates/goods_return_act.typ");

/// «Акт повернення товарів комітентові».
pub struct GoodsReturnAct;

impl PrintForm for GoodsReturnAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(GOODS_RETURN_ACT, TITLE)
            .document(GoodsReturn::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let (f, t) = (GoodsReturnHeader::F, GoodsReturnTotals::F);
        let total = doc.totals.read_or_default(t.total)?;
        let vat = doc.totals.read_or_default(t.vat)?;

        let mut totals = vec![("Разом за цінами прийняття".into(), format::amount(total))];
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
            info: vec![(
                "Договір комісії".into(),
                contract_text(ctx, doc.header.read(f.contract)?)?,
            )],
            sections: vec![(
                "Повернені товари".into(),
                goods_table(
                    ctx,
                    doc,
                    GoodsReturnTables::F.goods,
                    Priced::average(A.amount.any()),
                )?,
            )],
            totals,
            words: words::words_uah(total),
            words_label: "Разом повернуто на суму".into(),
            signatures: vec![
                our_signature("Повернув (комісіонер)", &org),
                their_signature("Прийняв (комітент)"),
            ],
            ..Default::default()
        };
        form.source(ctx, doc, TEMPLATE)
    }
}
