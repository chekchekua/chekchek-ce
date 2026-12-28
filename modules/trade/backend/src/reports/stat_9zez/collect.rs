//! The service lines of a quarter's documents with nonresidents: the data of form № 9-ЗЕЗ. The date
//! is that of the posted document that recognizes the service (the act): «дата фактичного надання
//! або одержання послуг на основі принципу нарахування (за виписаними рахунками)» (Роз'яснення
//! Держстату щодо показників форми № 9-ЗЕЗ від 09.06.2025, розд. І п. 4; the date of the document,
//! the same as for the revenue Кт 703 or the expense Кт 632), so a prepayment (Дт 312 Кт 681) is
//! never a line. The value is in the currency of the contract, without VAT (the reverse-charge VAT
//! of a tax invoice of type 14 is not part of the contract price (unverified)):
//!
//! * export: the service rows of «Реалізація товарів і послуг» to a nonresident, and the service
//!   rows of «Коригування реалізації» of such a sale (a decrease lowers and an increase raises the
//!   quarter of the adjustment);
//! * import: the service rows of «Надходження товарів і послуг» from a nonresident (a legal entity
//!   or an individual: Роз'яснення, розд. ІІ п. 1). A resident sole proprietor is not a
//!   nonresident, so his acts are not import (розд. ІІ п. 9);
//! * import too: the services of «Додаткові витрати на придбання» from a nonresident (a freight, an
//!   insurance, forwarding), one line for a document, with the КЗЕП of its «Послуга».

use module_sdk_ledger::core_catalogs::{CounterpartyData, CounterpartyKind};
use module_sdk_ledger::prelude::*;

use crate::documents::additional_costs::{AdditionalCostsHeader, CostKind};
use crate::documents::codes::{
    ADDITIONAL_COSTS, PURCHASE_RECEIPT, SALES_ADJUSTMENT, SALES_INVOICE,
};
use module_sdk_ledger::kernel::Currency;
use module_sdk_ledger::typed::{Currencies, TypedRow};

use crate::documents::common::{doc_vat_mode, read_doc_lines};
use crate::documents::customer_invoice::CustomerInvoiceTables;
use crate::documents::sales_adjustment::{SalesAdjustmentTables, is_increase};
use crate::documents::sales_invoice::SalesInvoiceHeader;
use crate::extensions::contract::{ContractStats, supply_mode_code};

/// The document types the rows of the form are built from.
pub const SOURCES: [&str; 4] = [
    SALES_INVOICE,
    SALES_ADJUSTMENT,
    PURCHASE_RECEIPT,
    ADDITIONAL_COSTS,
];

/// Export (a sale) or import (a purchase) of a service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Flow {
    Export,
    Import,
}

/// One service line of a document with a nonresident.
#[derive(Debug, Clone)]
pub struct Entry {
    pub flow: Flow,
    pub doc: Id,
    pub doc_title: String,
    pub counterparty_name: String,
    /// The alpha-2 country code of the nonresident; `None` if it is not filled in on the card.
    pub country: Option<String>,
    /// The name of the service; `None` when the document names no service.
    pub item_name: Option<String>,
    /// The КЗЕП code of the item; `None` if it is not filled in on the card.
    pub kzep: Option<String>,
    /// The letter code of the contract currency (`USD`).
    pub currency: String,
    /// Гр. Ж and К: «0» without a permit.
    pub permit: String,
    pub resolution: String,
    /// The code of the contract's main mode of supply (1–4).
    pub mode: &'static str,
    /// The value in the contract currency without VAT (negative for a decrease).
    pub amount: Amount,
}

struct Deal {
    country: Option<String>,
    counterparty_name: String,
    currency: String,
    permit: String,
    resolution: String,
    mode: &'static str,
}

fn zero_if_blank(s: String) -> String {
    let t = s.trim();
    if t.is_empty() {
        "0".to_string()
    } else {
        t.to_string()
    }
}

/// The deal of a document with a nonresident, `None` for a resident counterparty.
fn deal(ctx: &ReadCtx<'_>, doc: &Document) -> Result<Option<Deal>> {
    // The deal fields of a trade document (a sale, its adjustment, a receipt) share their names.
    let h = SalesInvoiceHeader::F;
    let Some(cp) = doc.header.read(h.counterparty)? else {
        return Ok(None);
    };
    let Some(card) = ctx.catalog_item_opt(&cp.id())? else {
        return Ok(None);
    };
    if card.data.read(CounterpartyData::F.kind)? != Some(CounterpartyKind::Nonresident) {
        return Ok(None);
    }
    let contract = match doc.header.read(h.contract)? {
        Some(c) => ctx.catalog_item_opt(&c.id())?,
        None => None,
    };
    let (currency, permit, resolution, mode) = match &contract {
        Some(c) => (
            module_sdk_ledger::fx::currency_of(ctx, c)?,
            c.data.text_at(ContractStats::F.export_permit_number)?,
            c.data.text_at(ContractStats::F.export_permit_resolution)?,
            supply_mode_code(c.data.read(ContractStats::F.service_supply_mode)?),
        ),
        None => (
            module_sdk_ledger::fx::UAH.to_string(),
            String::new(),
            String::new(),
            "1",
        ),
    };
    Ok(Some(Deal {
        country: module_sdk_ledger::core_catalogs::counterparty_country(&card.data)?,
        counterparty_name: card.name,
        currency,
        permit: zero_if_blank(permit),
        resolution: zero_if_blank(resolution),
        mode,
    }))
}

/// The line of «Додаткові витрати на придбання»: the services without VAT in the currency of the
/// contract. The customs payments are no service.
fn additional_costs(doc: &Document) -> Result<Option<(Option<Id>, Amount)>> {
    let h = AdditionalCostsHeader::F;
    if doc.header.read(h.kind)? == Some(CostKind::Customs) {
        return Ok(None);
    }
    let item = doc.header.read(h.service_item)?.map(|i| i.id());
    Ok(doc.header.read_number(h.amount)?.map(|a| (item, a)))
}

/// The service lines of the posted documents of `org` dated `from`..=`to` with nonresidents.
pub fn entries(ctx: &ReadCtx<'_>, org: Id, from: Date, to: Date) -> Result<Vec<Entry>> {
    let docs = ctx.all_documents(&DocFilter {
        org: Some(org),
        types: Some(SOURCES.map(String::from).to_vec()),
        from: Some(from),
        to: Some(to),
        status: Some(DocStatus::Posted),
        ascending: true,
        ..Default::default()
    })?;
    let mut out = Vec::new();
    for doc in docs {
        let Some(deal) = deal(ctx, &doc)? else {
            continue;
        };
        let flow = if doc.doc_type == SALES_INVOICE || doc.doc_type == SALES_ADJUSTMENT {
            Flow::Export
        } else {
            Flow::Import
        };
        let mut lines: Vec<(Option<Id>, Amount)> = Vec::new();
        if doc.doc_type == ADDITIONAL_COSTS {
            lines.extend(additional_costs(&doc)?);
        } else if doc.doc_type == SALES_ADJUSTMENT {
            // The row amounts of an adjustment are the change (before − after or after − before).
            let sign = if is_increase(&doc)? {
                Amount::from_int(1)
            } else {
                Amount::from_int(-1)
            };
            // The change in each row is in the currency of the contract; only its number is taken.
            let rows = doc.table_in(SalesAdjustmentTables::F.services, &Currencies::of(ctx))?;
            for r in rows {
                let net = r.change.total.amount() - r.change.vat.amount();
                let change = if sign.is_negative() { -net } else { net };
                lines.push((Some(r.item.id()), change));
            }
        } else {
            let mode = doc_vat_mode(ctx, &doc)?;
            // Reads the service rows of a trade document: their item and amounts (in the currency
            // of the contract; only the number is taken). The VAT of a rate is computed over the
            // goods and the services together.
            let goods = doc.table_in(CustomerInvoiceTables::F.goods, &Currencies::of(ctx))?;
            let rows = doc.table_in(CustomerInvoiceTables::F.services, &Currencies::of(ctx))?;
            let rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
            let (_, services) = read_doc_lines(&rates, &goods, &rows, mode, Currency::UAH);
            for l in services {
                lines.push((Some(l.item), l.cur.net()));
            }
        }
        if lines.is_empty() {
            continue;
        }
        let title = ctx
            .document_title(&doc.id)?
            .unwrap_or_else(|| doc.number.clone());
        for (item, amount) in lines {
            if amount.is_zero() {
                continue;
            }
            let card = item.map(|id| ctx.catalog_item_opt(&id)).transpose()?;
            let (item_name, kzep) = match card.flatten() {
                Some(c) => {
                    let code = c
                        .data
                        .text_at(module_sdk_ledger::core_catalogs::ItemData::F.kzep)?;
                    let code = code.trim().to_string();
                    (Some(c.name), (!code.is_empty()).then_some(code))
                }
                None => (None, None),
            };
            out.push(Entry {
                flow,
                doc: doc.id,
                doc_title: title.clone(),
                counterparty_name: deal.counterparty_name.clone(),
                country: deal.country.clone(),
                item_name,
                kzep,
                currency: deal.currency.clone(),
                permit: deal.permit.clone(),
                resolution: deal.resolution.clone(),
                mode: deal.mode,
                amount,
            });
        }
    }
    Ok(out)
}
