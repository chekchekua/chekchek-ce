//! The invariants of «Повернення товарів від покупця», checked on its structure
//! (`module_sdk_ledger::typed::DocInvariants`): the rows and their cost, a shop at sale prices, the
//! buyer's contract and the sale whose goods it returns. The pipeline runs them on posting together
//! with the generic checks and reports all errors at once (1001).

use module_sdk_ledger::ports::item_sets::parts_of;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocDraft, DocInvariants};

use super::model::{
    CustomerReturn, CustomerReturnGoodsRow, CustomerReturnGoodsRowDraft, CustomerReturnHeader,
    CustomerReturnTables,
};
use crate::documents::codes::CUSTOMER_RETURN;
use crate::documents::common::{
    GOODS, Side, check_base, check_lines, collect, line_draft, load_deal, no_rows, qty_by_item,
    refuse_free_rows,
};
use crate::documents::sales_invoice::costs::sale_costs;
use crate::ports::retail_pricing::refuse_sale_store;

line_draft!(CustomerReturnGoodsRowDraft);

/// The hint for a goods row of a customer return priced at 0,00.
pub const FREE_RETURN_HINT: &str = "повернення без ціни не проводиться: вкажіть ціну, за якою товар продано (з документа реалізації). Якщо покупець повертає товар, отриманий безоплатно (бонус, переданий документом «Безоплатна передача запасів»), це не повернення проданого: доходу за ним не було. Оформіть документ «Повернення безоплатно переданих запасів» на підставі тієї передачі: він поверне товар на склад за собівартістю передачі й зменшить податкові зобов'язання";

/// Read as a draft: its errors are reported together with the generic ones.
impl DocInvariants for CustomerReturn {
    type Reading = DocDraft<CustomerReturn>;

    // Invariants run when the document is saved or posted (Phase::Commit), with posting reads.
    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let (h, goods) = (CustomerReturnHeader::F, CustomerReturnTables::F.goods);
        let rows = &doc.tables.goods;
        if rows.is_empty() {
            errors.push(no_rows(goods, false));
        }
        check_lines(ctx, doc.doc.date, goods, rows, errors)?;
        // A sale at 0,00 is not posted, so a return at 0,00 is either a missed price or a return of
        // bonus goods, which were never sold (НП(С)БО 15 п. 7): those have a return
        // document of their own.
        refuse_free_rows(goods, rows, FREE_RETURN_HINT, errors);
        for (i, row) in rows.iter().enumerate() {
            if row.cost.is_some_and(Amount::is_negative) {
                errors.push(goods.row_error(
                    i,
                    CustomerReturnGoodsRow::F.cost,
                    "собівартість не може бути від'ємною",
                ));
            }
        }
        refuse_sale_store(
            ctx,
            &doc.doc.org,
            &doc.doc.doc_type,
            h.warehouse,
            doc.header.warehouse,
            errors,
        )?;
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
        if let Some(sale) = doc.header.sale {
            let sale = ctx.document(&sale.id())?;
            check_base(
                ctx,
                &doc.doc,
                &sale,
                h.sale.name(),
                "реалізації",
                CUSTOMER_RETURN,
                errors,
            )?;
            check_sold_sets(doc, ctx, &sale, errors)?;
        } else {
            for (i, row) in rows.iter().enumerate() {
                if let Some(item) = row.item
                    && !parts_of(ctx, item)?.is_empty()
                {
                    errors.push(goods.row_error(
                        i,
                        CustomerReturnGoodsRow::F.item,
                        "набір повертається складовими за собівартістю реалізації: вкажіть реалізацію, за якою його продано",
                    ));
                }
            }
        }
        Ok(())
    }
}

/// A set the sale wrote off by its parts comes back whole, at the cost of that sale: a tax invoice
/// has it as one line, so an adjustment changes only its quantity or price (ПКУ п. 192.1).
fn check_sold_sets(
    doc: &DocDraft<CustomerReturn>,
    ctx: &dyn module_sdk_ledger::PostingReads,
    sale: &Document,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let sets = sale_costs(ctx, sale)?.sets;
    if sets.is_empty() {
        return Ok(());
    }
    let goods = CustomerReturnTables::F.goods;
    let sold = qty_by_item(sale, GOODS)?;
    for (i, row) in doc.tables.goods.iter().enumerate() {
        let Some(item) = row.item.map(|r| r.id()) else {
            continue;
        };
        if row.cost.is_some() && sets.iter().any(|s| s.item == item) {
            errors.push(goods.row_error(
                i,
                CustomerReturnGoodsRow::F.cost,
                "складові набору повертаються за собівартістю реалізації: очистьте поле",
            ));
        }
        if sold.contains_key(&item) {
            continue;
        }
        if let Some(set) = sets.iter().find(|s| s.has_part(item)) {
            errors.push(goods.row_error(
                i,
                CustomerReturnGoodsRow::F.item,
                format!(
                    "це складова набору «{}»: поверніть цілий набір, а решту продайте новою реалізацією",
                    ctx.repr(&set.item.to_string())?
                ),
            ));
        }
    }
    Ok(())
}
