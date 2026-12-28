//! The goods bought with VAT whose card says that they are sold without VAT, in an invoice without
//! «Використання придбання».
//!
//! The tax credit of such an invoice stays whole, and the sale does not compensate it either: a
//! sale charges the liabilities of п. 198.5 ПКУ at the rate of the item card, and the card of these
//! goods has none. пп. «а», «б» п. 198.5 ПКУ require the liabilities once the goods are used in such
//! supplies. Only the payer knows how the goods will be used, so the invoice asks and books nothing.

use std::collections::BTreeMap;

use module_sdk_ledger::core_catalogs::ItemData;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::vat::VatRate;
use module_sdk_ledger::vat::benefits::compensation_excluded;

use super::IncomingTaxInvoiceHeader;
use crate::domain::text::quoted;
use crate::invoices::documents::rows::{InvoiceRow, ROWS};
use crate::model::rates::money;

/// The text of the warning of an incoming tax invoice, `None` if its use is chosen or no row is of
/// such goods. The goods of a benefit to which the law does not apply п. 198.5
/// ([`compensation_excluded`]) owe no liabilities and are not named.
pub fn unmarked_exempt_goods(ctx: &dyn PostingReads, doc: &Document) -> Result<Option<String>> {
    let h = IncomingTaxInvoiceHeader::F;
    if !doc.header.blank_at(h.credit_usage) {
        return Ok(None);
    }
    let f = InvoiceRow::F;
    // The VAT of each item, the items by their names.
    let mut goods: BTreeMap<String, Amount> = BTreeMap::new();
    let mut others = false;
    for row in doc.rows(ROWS) {
        let vat = row.read_or_default(f.vat)?;
        if !vat.is_positive() {
            continue;
        }
        let item = row.read(f.item)?;
        let card = match &item {
            Some(item) => ctx.catalog_item_opt(&item.id())?,
            None => None,
        };
        let untaxed = match &card {
            Some(card) => card
                .data
                .read(ItemData::F.vat_rate)?
                .is_some_and(|rate| matches!(rate, VatRate::Exempt | VatRate::NotObject)),
            None => false,
        };
        match card {
            Some(card)
                if untaxed && compensation_excluded(ctx, doc.date, None, item)?.is_none() =>
            {
                *goods.entry(card.name).or_default() += vat;
            }
            _ => others = true,
        }
    }
    if goods.is_empty() {
        return Ok(None);
    }

    let total: Amount = goods.values().copied().sum();
    let list: Vec<String> = goods
        .iter()
        .map(|(name, vat)| format!("{}: ПДВ {}", quoted(name), money(*vat)))
        .collect();
    let what_to_do = if others {
        format!(
            "Поле «Використання придбання» діє на всю накладну, а в ній є й інші рядки з ПДВ: нарахуйте зобов'язання на {} окремо ручною операцією (Дт 949 Кт 641), коли товар почнуть використовувати без ПДВ",
            money(total)
        )
    } else {
        "Якщо так і буде, виберіть «Використання придбання»: «Лише у звільнених операціях» або «Лише в операціях, що не є об'єктом оподаткування»".to_string()
    };
    Ok(Some(format!(
        "За карткою номенклатури ці товари продають без ПДВ, а куплено їх з ПДВ — {}. Податковий кредит лишається повністю, і під час продажу програма зобов'язань за п. 198.5 ПКУ не нарахує. {what_to_do}",
        list.join("; ")
    )))
}
