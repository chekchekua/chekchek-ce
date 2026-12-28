//! The provider of the port `module_sdk_ledger::ports::GoodsPapers` for the documents of trade: the
//! supplier's document of a receipt with its own number and date, the waybill of a sale and the
//! waybills of returns, with the value of their goods. An entrepreneur's «Облік товарних запасів»
//! (Порядок № 496, розд. II п. 3) records them in графи 3–8.

use module_sdk_ledger::kernel::Currency;
use module_sdk_ledger::ports::{GoodsPaper, GoodsPaperLine, GoodsPapers, ShopMove};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use crate::documents::codes;
use crate::documents::common::{GOODS, document_currency};
use crate::documents::model::SaleGoodsRow;
use crate::documents::purchase_receipt::PurchaseReceiptHeader;

/// [`GoodsPapers`] over the documents of trade.
pub struct TradePapers;

impl GoodsPapers for TradePapers {
    fn paper(&self, ctx: &dyn PostingReads, doc: &Document) -> Result<Option<GoodsPaper>> {
        let kind = match doc.doc_type.as_str() {
            codes::PURCHASE_RECEIPT => "Накладна постачальника",
            codes::SALES_INVOICE => "Видаткова накладна",
            codes::SUPPLIER_RETURN => "Накладна на повернення постачальнику",
            codes::CUSTOMER_RETURN => "Накладна на повернення від покупця",
            _ => return Ok(None),
        };
        let h = PurchaseReceiptHeader::F;
        let (number, date) = if doc.doc_type == codes::PURCHASE_RECEIPT {
            (
                doc.header.read(h.supplier_number)?,
                doc.header.read(h.supplier_date)?,
            )
        } else {
            (None, None)
        };
        Ok(Some(GoodsPaper {
            kind,
            date,
            number,
            lines: lines(ctx, doc)?,
        }))
    }

    fn shop_moves(&self, _: &dyn PostingReads, _: &Id, _: Date) -> Result<Vec<ShopMove>> {
        Ok(Vec::new())
    }
}

/// The goods of the document with their totals (the item and the amounts of a row have the same
/// keys in every document of trade); `None` in a foreign currency.
fn lines(ctx: &dyn PostingReads, doc: &Document) -> Result<Option<Vec<GoodsPaperLine>>> {
    if document_currency(ctx, doc)? != Currency::UAH {
        return Ok(None);
    }
    let f = SaleGoodsRow::F;
    let mut out = Vec::new();
    for row in doc.rows(GOODS) {
        let Some(item) = row.read(f.item)? else {
            continue;
        };
        let total = match row.read_number(f.line.total)? {
            Some(total) => total,
            // A row that is given free of charge has no amount.
            None => Amount::ZERO,
        };
        out.push(GoodsPaperLine { item, total });
    }
    Ok(Some(out))
}

/// Provides the port.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn GoodsPapers>(TradePapers);
}
