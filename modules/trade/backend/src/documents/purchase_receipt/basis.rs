//! «Надходження» entered «на підставі» of «Рахунок постачальника»: the rows of the invoice that the
//! posted receipts of the same invoice have not brought yet.

use module_sdk_ledger::InteractiveReads;
use module_sdk_ledger::meta::derived;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocDraft, FromBasis, Remainder, Taken, TypedRow};

use super::model::{PurchaseReceipt, PurchaseReceiptHeader, PurchaseReceiptTables};
use crate::documents::codes::PURCHASE_RECEIPT;
use crate::documents::common::invoice_rest::{InvoiceVat, not_taken};
use crate::documents::model::PricesFields;
use crate::documents::supplier_invoice::SupplierInvoice;

/// «Надходження» на підставі «Рахунку постачальника»: takes the invoice's deal, «Ціни» and term, and
/// its rows (item, price, rate) with the quantity not received yet; the amounts are recalculated.
/// «Вхідний номер» and «Вхідна дата» stay blank: they are those of the supplier's waybill or act,
/// not of the invoice. An invoice received in full has nothing left for another receipt.
impl FromBasis<SupplierInvoice> for PurchaseReceipt {
    fn from_basis(
        basis: &DocDraft<SupplierInvoice>,
        taken: &Taken,
        ctx: &dyn InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let (h, b) = (PurchaseReceiptHeader::F, &basis.header);
        if let Some(v) = b.counterparty {
            doc.header.write(h.counterparty, v);
        }
        if let Some(v) = b.contract {
            doc.header.write(h.contract, v);
        }
        // Copies the invoice's «Ціни» on purpose: they are of the invoice.
        let vat = InvoiceVat::of(ctx, &basis.doc, doc)?;
        if let Some(v) = vat.mode(b.prices.vat_mode) {
            doc.header.write(PricesFields::F.vat_mode, v);
            derived::take(&mut doc.header, PricesFields::F.vat_mode.name());
        }
        if let Some(v) = b.due_date {
            doc.header.write(h.due_date, v);
        }

        let t = PurchaseReceiptTables::F;
        let left = taken.rest(|docs| {
            let receipts: Vec<&Document> = docs
                .iter()
                .filter(|d| d.doc_type == PURCHASE_RECEIPT)
                .collect();
            Ok((
                not_taken(&basis.tables.goods, &receipts, t.goods.name())?,
                not_taken(&basis.tables.services, &receipts, t.services.name())?,
            ))
        })?;
        let (goods, services) = left.get();
        let invoiced = !basis.tables.goods.is_empty() || !basis.tables.services.is_empty();
        if invoiced && goods.is_empty() && services.is_empty() {
            return Err(Error::business(format!(
                "За рахунком {} усе вже отримано — для нового надходження внесіть новий рахунок постачальника або введіть надходження без підстави",
                basis.doc.number
            )));
        }
        *doc.rows_mut(t.goods.name()) = vat.rows(goods.clone());
        *doc.rows_mut(t.services.name()) = vat.rows(services.clone());
        Ok(left.map(|_| ()))
    }
}
