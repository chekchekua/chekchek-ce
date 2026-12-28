//! The row of a tax invoice on a purchase whose rows name the goods that the service joins, not
//! what is bought (`Cap::ServicesOnGoods`: «Додаткові витрати на придбання»): the one service of
//! its header ([`ServiceHeader`]). The supplier's invoice on a delivery has the delivery in it, not
//! the sugar it brought (п. 201.1 «е» ПКУ: the description of what is supplied).

use module_sdk_ledger::core_catalogs::ItemData;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, TypedRow};
use module_sdk_ledger::vat::{ServiceHeader, supply};

use crate::invoices::documents::contract_key;
use crate::invoices::documents::rows::{self, InvoiceRow};

/// A row that names the service: the item of the header with its code and unit, else the label of
/// the kind of the service, else the contract it is bought under. A document without all of them has
/// a blank description, and the check of the invoice asks for it.
pub(super) fn named_row(ctx: &dyn module_sdk_ledger::BoundedReads, src: &Document) -> Result<Row> {
    let h = ServiceHeader::F;
    let f = InvoiceRow::F;
    let mut row = Row::new();
    let card = match src.header.read(h.service_item)? {
        Some(item) => ctx.catalog_item_opt(&item.id())?,
        None => None,
    };
    if let Some(card) = card {
        rows::set(&mut row, f.item, Ref::new(card.id));
        rows::set_taken(&mut row, f.description, card.name.clone());
        rows::set_taken(&mut row, f.uktzed, supply::item_code(&card)?);
        if let Some(unit) = card.data.read(ItemData::F.unit)? {
            rows::set_taken(&mut row, f.unit, unit);
        }
    } else if let Some(name) = kind_label(ctx, src)? {
        rows::set_taken(&mut row, f.description, name);
    } else if let Some(contract) = contract_key(src)?.contract {
        let name = ctx.repr(&contract.to_string())?;
        rows::set_taken(
            &mut row,
            f.description,
            format!("Послуги за договором «{name}»"),
        );
    }
    Ok(row)
}

/// The label of the kind of the service in the form of the document; `None` if it names none.
fn kind_label(ctx: &dyn module_sdk_ledger::BoundedReads, src: &Document) -> Result<Option<String>> {
    let f = ServiceHeader::F.service_kind;
    let Some(kind) = src.header.read(f)? else {
        return Ok(None);
    };
    let meta = ctx.app().document_meta(&src.doc_type);
    Ok(meta
        .and_then(|m| m.header_field(f.name()))
        .map(|field| field.enum_label(&kind).to_string()))
}
