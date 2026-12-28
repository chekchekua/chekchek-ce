//! «Форма ведення обліку товарних запасів» `fop.goods_stock_sheet_form` (додаток до Порядку № 496):
//! prints the saved form as it was formed, with its version and the day of forming.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{self, Frame, Table};
use module_sdk_ledger::print::format;
use module_sdk_ledger::report::period_subtitle;

use crate::documents::fop_goods_stock_sheet::{GoodsStockSheet, SheetLine, SheetTables};
use crate::queries::goods_stock_sheet::{Covers, version_of};
use crate::reports::fop_goods_stock::TITLE;
use crate::reports::fop_goods_stock::print::fop_goods_stock_form::{
    FormPrint, TEMPLATE, columns, details,
};
use module_sdk_ledger::typed::Kind;

/// Code of the form.
pub const GOODS_STOCK_SHEET_FORM: &str = "fop.goods_stock_sheet_form";

/// «Форма ведення обліку товарних запасів» of a saved form.
pub struct GoodsStockSheetForm;

impl PrintForm for GoodsStockSheetForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(GOODS_STOCK_SHEET_FORM, TITLE)
            .document(GoodsStockSheet::CODE)
            .default_form()
            .landscape()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "збережена форма обліку товарних запасів друкується з документа",
            ));
        };
        let covers = Covers::of(doc)?;
        let on = match covers {
            Some(c) => c.to,
            None => doc.date,
        };
        let (name, mut info) = details(ctx, &doc.org, on, covers.and_then(|c| c.place))?;
        info.push(json!([
            "Версія форми",
            match version_of(doc)? {
                Some(version) => version.to_string(),
                None => "не проведено".to_string(),
            }
        ]));
        info.push(json!(["Дата формування", format::date(doc.date)]));

        let data = serde_json::to_value(FormPrint {
            frame: Frame::document(ctx, doc, TITLE).landscape(true).to_json(),
            title: TITLE,
            // A draft without its period prints without it.
            subtitle: covers
                .map(|c| period_subtitle(c.from, c.to))
                .into_iter()
                .collect(),
            info,
            lines: table(&doc.table(SheetTables::F.records)?).to_json(),
            signatures: vec![data::signature("Фізична особа — підприємець", "", &name)],
        })?;
        Ok(PrintSource::new(
            TEMPLATE,
            data,
            data::document_file_name(TITLE, doc),
        ))
    }
}

/// Графи 1–9 as saved.
fn table(lines: &[SheetLine]) -> Table {
    let amount = |v: Option<Amount>| v.map(format::amount).into_iter().collect::<String>();
    let mut t = columns();
    for l in lines {
        t.row(vec![
            l.record_number.to_string(),
            format::date(l.record_date),
            l.paper_kind.clone(),
            format::date(l.paper_date),
            l.paper_number.clone(),
            l.party.iter().cloned().collect(),
            amount(l.received_value),
            amount(l.issued_value),
            l.remark.iter().cloned().collect(),
        ]);
    }
    t.fit_width(data::LANDSCAPE_WIDTH_MM);
    t
}
