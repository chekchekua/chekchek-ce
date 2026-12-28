//! Invariants of a sale over its structure (`module_sdk_ledger::typed::DocInvariants`): the rows,
//! the warehouse, a shop at sale prices, the customs declaration of an export and the contract. The
//! pipeline runs them on posting with the generic checks, reporting all errors together (1001).

use module_sdk_ledger::ports::item_sets::{part_of_other_vat, parts_of};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocDraft, DocInvariants};

use super::model::{SalesInvoice, SalesInvoiceHeader, SalesInvoiceTables};
use crate::documents::common::service_revenue::names_rent;
use crate::documents::common::{
    CUSTOMS_NUMBER_FORMAT, Side, check_lines, collect, customs_number_ok, is_export_sale,
    line_draft, load_deal, no_rows, refuse_free_rows, refuse_free_rows_but,
};
use crate::documents::model::{SaleGoodsRow, SaleServiceRow, SaleServiceRowDraft};

line_draft!(SaleServiceRowDraft);
use crate::ports::lease_acts;
use crate::ports::retail_pricing::refuse_sale_store;

/// The hint for a sale's goods row with the price 0,00.
pub const FREE_GOODS_HINT: &str = "товар без оплати оформіть документом «Безоплатна передача запасів» з призначенням «Стимулювання збуту»; якщо ціну пропущено — заповніть її";

/// The hint for a sale's service row with the price 0,00 and no «Безоплатно» mark.
pub const FREE_SERVICE_HINT: &str = "якщо ціну пропущено — вкажіть її. Якщо послугу надано безоплатно — позначте рядок «Безоплатно»: доходу не буде, а податкові зобов'язання з ПДВ з бази, не нижчої за ціну придбання послуги (п. 188.1 ПКУ), підуть на витрати підприємства";

/// Read as a draft: its errors are reported together with the generic ones.
impl DocInvariants for SalesInvoice {
    type Reading = DocDraft<SalesInvoice>;

    // Invariants run when the document is saved or posted (Phase::Commit), with posting reads.
    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let (h, t) = (SalesInvoiceHeader::F, SalesInvoiceTables::F);
        let (header, tables) = (&doc.header, &doc.tables);
        if tables.goods.is_empty() && tables.services.is_empty() {
            errors.push(no_rows(t.goods, true));
        }
        check_lines(ctx, doc.doc.date, t.goods, &tables.goods, errors)?;
        check_lines(ctx, doc.doc.date, t.services, &tables.services, errors)?;
        // Goods are not sold at the price 0,00: bonus goods go through «Безоплатна передача
        // запасів» on 93.
        refuse_free_rows(t.goods, &tables.goods, FREE_GOODS_HINT, errors);
        // A service at 0,00 is posted only if marked «Безоплатно» (ПКУ пп. «б» пп. 14.1.13,
        // пп. 14.1.203, п. 188.1), and the mark is not a discount on a priced service.
        refuse_free_rows_but(
            t.services,
            &tables.services,
            FREE_SERVICE_HINT,
            |r| r.free_of_charge == Some(true),
            errors,
        );
        for (i, row) in tables.services.iter().enumerate() {
            if row.free_of_charge == Some(true) && row.line.price.is_some_and(|p| p.is_positive()) {
                errors.push(t.services.row_error(
                    i,
                    SaleServiceRow::F.free_of_charge,
                    "позначка «Безоплатно» — лише для послуги з ціною 0,00: приберіть позначку або ціну",
                ));
            }
            if row.free_of_charge == Some(true) && row.free_purpose.is_none() {
                errors.push(t.services.row_error(
                    i,
                    SaleServiceRow::F.free_purpose,
                    "оберіть призначення безоплатної послуги: стимулювання збуту (рахунок 93) чи інше безоплатне надання (949)",
                ));
            }
        }
        if !tables.goods.is_empty() && header.warehouse.is_none() {
            errors.push(
                h.warehouse
                    .error("Вкажіть склад, з якого відвантажуються товари"),
            );
        }
        refuse_sale_store(
            ctx,
            &doc.doc.org,
            &doc.doc.doc_type,
            h.warehouse,
            header.warehouse,
            errors,
        )?;
        check_sets(doc, ctx, errors)?;
        super::resold::check(doc, ctx, errors)?;
        check_customs_declaration(doc, ctx, errors)?;
        if let Some(contract) = header.contract
            && names_rent(ctx, contract, doc.doc.date, &tables.services)?
            && let Some(refusal) = lease_acts::refusal(ctx, &contract.id(), doc.doc.date)?
            && !already_posted(ctx, &doc.doc)?
        {
            errors.push(h.contract.error(refusal));
        }
        collect(
            errors,
            load_deal(
                ctx,
                &doc.doc,
                Side::Customer,
                h.counterparty.name(),
                h.contract.name(),
            ),
        )?;
        Ok(())
    }
}

/// Whether the sale is posted already. An earlier version of the program posted the act of a month
/// whose rent was received as a lease payment, so such a sale is posted and saved again, and only a
/// new posting is refused. The checks of a posting read the version being saved, so a change of a
/// posted sale is not refused either.
fn already_posted(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    Ok(ctx
        .document_opt(&doc.id)?
        .is_some_and(|stored| stored.is_posted()))
}

/// A set sold by its parts is one line of a tax invoice at one rate, and an exemption cannot be
/// waived (ПКУ п. 30.4, 194.1): the cards may have changed since the composition was saved.
fn check_sets(
    doc: &DocDraft<SalesInvoice>,
    ctx: &dyn module_sdk_ledger::BoundedReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    if !ctx.is_vat_payer(&doc.doc.org, doc.doc.date)? {
        return Ok(());
    }
    for (i, row) in doc.tables.goods.iter().enumerate() {
        let Some(set) = row.item else { continue };
        let parts = parts_of(ctx, set)?;
        if let Some(part) = part_of_other_vat(ctx, set, parts.iter().map(|p| p.item))? {
            errors.push(SalesInvoiceTables::F.goods.row_error(
                i,
                SaleGoodsRow::F.item,
                format!(
                    "ставка ПДВ або код пільги складової «{}» інші, ніж у набору: зберіть набір документом «Комплектація» або продайте складові окремими рядками",
                    ctx.repr(&part.id().to_string())?
                ),
            ));
        }
    }
    Ok(())
}

/// Checks the customs declaration fields: they are allowed only for an export sale of goods (a
/// contract with the mode «Експорт», regardless of the buyer's residence), and the number must have
/// the format of `DGNUM_MD`. The date is not tied to the document date: the declaration may be
/// drawn up before the shipment or at the border after it, and the tax liabilities follow the
/// declaration (п. 187.1 ПКУ).
fn check_customs_declaration(
    doc: &DocDraft<SalesInvoice>,
    ctx: &dyn module_sdk_ledger::BoundedReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let h = SalesInvoiceHeader::F;
    let number = doc
        .header
        .customs_declaration_number
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty());
    let date = doc.header.customs_declaration_date;
    if number.is_none() && date.is_none() {
        return Ok(());
    }
    if !is_export_sale(ctx, &doc.doc)? {
        let field = if number.is_none() {
            h.customs_declaration_date.name()
        } else {
            h.customs_declaration_number.name()
        };
        errors.push(FieldError::new(
            field,
            "Митну декларацію вказують лише для експорту товарів — за договором з режимом ПДВ «Експорт». Товар нерезидентові, переданий в Україні без вивезення, оподатковується за ставкою з картки товару",
        ));
        return Ok(());
    }
    if number.is_some_and(|n| !customs_number_ok(n)) {
        errors.push(h.customs_declaration_number.error(CUSTOMS_NUMBER_FORMAT));
    }
    if doc.tables.goods.is_empty() {
        errors.push(h.customs_declaration_number.error(
            "Митну декларацію оформлюють на вивезення товарів, а в документі немає товарів",
        ));
    }
    Ok(())
}
