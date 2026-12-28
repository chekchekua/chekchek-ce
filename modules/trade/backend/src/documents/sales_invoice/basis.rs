//! «Реалізація» entered «на підставі» of «Рахунок покупцю»: the rows of the invoice that the posted
//! sales of the same invoice have not shipped yet.

use module_sdk_ledger::meta::derived;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, FieldSet, FromBasis, Remainder, Taken, TypedDocument, TypedRow,
};

use super::model::{SalesInvoice, SalesInvoiceHeader, SalesInvoiceTables};
use crate::documents::codes::SALES_INVOICE;
use crate::documents::common::invoice_rest::{InvoiceVat, not_taken};
use crate::documents::customer_invoice::CustomerInvoice;
use crate::documents::model::PricesFields;

/// «Реалізація» на підставі «Рахунку покупцю»: takes the invoice's header (the same fields) and its
/// rows (item, price, rate) with the quantity not shipped yet; the amounts are recalculated. An
/// invoice shipped in full has nothing left for another sale.
impl FromBasis<CustomerInvoice> for SalesInvoice {
    fn from_basis(
        basis: &DocDraft<CustomerInvoice>,
        taken: &Taken,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        take_header(&basis.header, doc);
        let vat = InvoiceVat::of(ctx, &basis.doc, doc)?;
        // Copies the invoice's «Ціни» on purpose: they are of the invoice.
        if let Some(v) = vat.mode(basis.header.prices.vat_mode) {
            doc.header.write(PricesFields::F.vat_mode, v);
            derived::take(&mut doc.header, PricesFields::F.vat_mode.name());
        }
        let t = SalesInvoiceTables::F;
        let left = taken.rest(|docs| {
            let sales: Vec<&Document> = docs
                .iter()
                .filter(|d| d.doc_type == SALES_INVOICE)
                .collect();
            Ok((
                not_taken(&basis.tables.goods, &sales, t.goods.name())?,
                not_taken(&basis.tables.services, &sales, t.services.name())?,
            ))
        })?;
        let (goods, services) = left.get();
        let invoiced = !basis.tables.goods.is_empty() || !basis.tables.services.is_empty();
        if invoiced && goods.is_empty() && services.is_empty() {
            return Err(Error::business(format!(
                "За рахунком {} усе вже відвантажено — для нового відвантаження створіть новий рахунок або реалізацію без підстави",
                basis.doc.number
            )));
        }
        *doc.rows_mut(t.goods.name()) = vat.rows(goods.clone());
        *doc.rows_mut(t.services.name()) = vat.rows(services.clone());
        // For an invoice without a warehouse the derived one applies, as without a base document
        // (`common::returns::WAREHOUSE_RULE`).
        Ok(left.map(|_| ()))
    }
}

/// Writes the header of the invoice `b` into the sale `doc`.
fn take_header(
    b: &<<CustomerInvoice as TypedDocument>::Header as FieldSet>::Draft,
    doc: &mut Document,
) {
    let h = SalesInvoiceHeader::F;
    if let Some(v) = b.counterparty {
        doc.header.write(h.counterparty, v);
    }
    if let Some(v) = b.contract {
        doc.header.write(h.contract, v);
    }
    if let Some(v) = b.warehouse {
        doc.header.write(h.warehouse, v);
    }
    if let Some(v) = b.due_date {
        doc.header.write(h.due_date, v);
    }
    if let Some(v) = b.bank_account {
        doc.header.write(h.bank_account, v);
    }
}
