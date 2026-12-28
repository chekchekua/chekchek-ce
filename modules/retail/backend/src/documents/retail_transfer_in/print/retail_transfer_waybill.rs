//! «Накладна на внутрішнє переміщення (передача в магазин)» (`retail.transfer_waybill`) of
//! `retail.transfer_in`: the cost from the wholesale warehouse, the retail price and the markup of
//! every row.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Col, Table},
};
use module_sdk_ledger::print::{format, words};

use crate::documents::codes::RETAIL_TRANSFER_IN;
use crate::documents::common::item_info;
use crate::documents::retail_transfer_in::{TransferInHeader, TransferInTables};
use crate::print::common::{
    DOC_TEMPLATE, Form, document, info, item_text, section, shown, source, store_mvo, store_of,
    store_text,
};
use module_sdk_ledger::core_catalogs::WarehouseData;
use module_sdk_ledger::kinds::{Item, Warehouse};
use module_sdk_ledger::typed::{FieldSet, Kind, Ref};

/// The cost and markup of each row of a transfer into a store as the document is read: for a posted
/// one, the cost and the markup that its entries book.
fn transfer_costs(doc: &Document) -> Result<Vec<(Amount, Amount)>> {
    // A posted document is read with the cost and markup of its entries in the rows (the type's
    // cost columns); a draft, with the estimates of its fill.
    Ok(doc
        .table_draft(TransferInTables::F.goods)
        .strict()?
        .iter()
        .map(|r| (shown(r.cost_estimate), shown(r.markup_estimate)))
        .collect())
}

/// The names of the cost columns: goods come to the store for what they were bought for, own
/// products for what it cost to make them.
struct CostLabels {
    unit: &'static str,
    sum: &'static str,
    /// The note under the table of a draft.
    estimate: &'static str,
}

impl CostLabels {
    fn of(ctx: &PrintCtx<'_>, items: impl Iterator<Item = Ref<Item>>) -> Result<CostLabels> {
        let mut own_products = false;
        for item in items {
            own_products |= item_info(ctx, item)?.own_product();
        }
        Ok(if own_products {
            CostLabels {
                unit: "Собівартість одиниці",
                sum: "Сума за собівартістю",
                estimate: "Собівартість — оцінка за даними обліку: остаточну розраховує проведення.",
            }
        } else {
            CostLabels {
                unit: "Ціна закупівельна",
                sum: "Сума закупівельна",
                estimate: "Закупівельна ціна — оцінка за даними обліку: остаточну собівартість розраховує проведення.",
            }
        })
    }
}

/// Code of «Накладна на внутрішнє переміщення (передача в магазин)».
pub const TRANSFER_WAYBILL: &str = "retail.transfer_waybill";

/// «Накладна на внутрішнє переміщення (передача в магазин)» (`retail.transfer_in`).
pub struct TransferWaybill;

impl PrintForm for TransferWaybill {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(
            TRANSFER_WAYBILL,
            "Накладна на внутрішнє переміщення (передача в магазин)",
        )
        .document(RETAIL_TRANSFER_IN)
        .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let title = "Накладна на внутрішнє переміщення";
        let doc = document(input, title)?;
        let h = TransferInHeader::read_draft(&doc.header).strict()?;
        let store = store_of(ctx, doc)?;
        let mut form = Form::document(ctx, doc, title)?;
        let from = match h.warehouse_from {
            Some(w) => ctx.catalog_item(&w.id())?,
            None => CatalogItem::new(Warehouse::CODE, ""),
        };
        let rows = doc.table_draft(TransferInTables::F.goods).strict()?;
        let cost_labels = CostLabels::of(ctx, rows.iter().filter_map(|row| row.item))?;
        let mut t = Table::new(vec![
            Col::center("№"),
            Col::text("Товар", 2),
            Col::center("Од."),
            Col::number("Кількість"),
            Col::number(cost_labels.unit),
            Col::number(cost_labels.sum),
            Col::number("Ціна роздрібна"),
            Col::number("Сума роздрібна"),
            Col::number("Націнка"),
        ]);
        t.numbers = true;
        let (mut cost_t, mut sale_t, mut markup_t) = (Amount::ZERO, Amount::ZERO, Amount::ZERO);
        let costs = transfer_costs(doc)?;
        for (i, (row, (cost, markup))) in rows.iter().zip(costs).enumerate() {
            let item = item_text(ctx, row.item)?;
            let qty = shown(row.qty);
            let sale = shown(row.sale);
            cost_t += cost;
            sale_t += sale;
            markup_t += markup;
            t.row(vec![
                (i + 1).to_string(),
                item.name,
                item.unit,
                format::qty(qty),
                // saturate: a line of zero quantity prints no unit cost (zero)
                format::price(cost.unit_price(qty).unwrap_or_default()),
                format::amount(cost),
                format::price(shown(row.price)),
                format::amount(sale),
                format::amount(markup),
            ]);
        }
        t.bold_row(vec![
            String::new(),
            "Разом".into(),
            String::new(),
            String::new(),
            String::new(),
            format::amount(cost_t),
            String::new(),
            format::amount(sale_t),
            format::amount(markup_t),
        ]);
        t.fit_width(data::LANDSCAPE_WIDTH_MM);
        let mvo = store_mvo(ctx, &store, doc.date)?;
        let sender = module_sdk_ledger::people::signatory_of(
            ctx,
            from.data_draft::<WarehouseData>().strict()?.responsible,
            doc.date,
        )?;
        let mut sec = section(None, &t, vec![]);
        if doc.status != DocStatus::Posted {
            sec = sec.note(cost_labels.estimate);
        }
        form.info = info(&[
            ("Відправник", format!("склад «{}»", from.name)),
            ("Отримувач", format!("магазин {}", store_text(&store))),
        ]);
        form.sections = vec![sec];
        form.words = Some(words::words_uah(sale_t));
        form.words_label = Some("Усього в роздрібних цінах".into());
        form.signatures = vec![
            data::signatory_signature("Відпустив", sender.as_ref()),
            data::signatory_signature("Прийняв (матеріально відповідальна особа)", mvo.as_ref()),
        ];
        source(
            DOC_TEMPLATE,
            &form.landscape(),
            data::document_file_name("Накладна на передачу в магазин", doc),
        )
    }
}
