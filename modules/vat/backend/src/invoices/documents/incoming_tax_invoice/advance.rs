//! The registration of the tax invoice that the supplier drew up on an advance, «на підставі» the
//! payment.

use module_sdk_ledger::caps::refs::{MoneyPaymentBankDeal, MoneyPaymentCashDeal};
use module_sdk_ledger::cash::DealView;
use module_sdk_ledger::meta::derived;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{ByCap, CapSource, FromBasis, Remainder, Taken};

use super::{H, IncomingTaxInvoice, purchase_remainder, registered};
use crate::invoices::documents::generator::rows_for_advance;
use crate::invoices::documents::rows::{self, ROWS};

/// A registration «на підставі» an advance to the supplier: his tax invoice is drawn up on the day
/// of the payment, the first event of the purchase (п. 187.1, 198.2 ПКУ).
macro_rules! on_an_advance {
    ($($marker:ty),* $(,)?) => {$(
        impl FromBasis<ByCap<$marker>> for IncomingTaxInvoice {
            fn from_basis(
                basis: &CapSource<DealView>,
                taken: &Taken,
                ctx: &dyn module_sdk_ledger::InteractiveReads,
                doc: &mut Document,
            ) -> Result<Remainder<()>> {
                taken.rest(|took| fill_from_advance(ctx, basis, doc, &registered(took)))
            }
        }
    )*};
}

on_an_advance!(MoneyPaymentBankDeal, MoneyPaymentCashDeal);

/// Fills a registration of the tax invoice that the supplier drew up on our advance, the payment
/// `source`: the supplier, the contract, the date (that of the payment, when blank) and the part of
/// the first event that the payment raised and no other registration on it took. The rows are those
/// of the supplier's invoice the payment pays, in the paid part; without one, a row for every rate
/// of the advance, which the accountant describes by the received tax invoice.
fn fill_from_advance(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    source: &CapSource<DealView>,
    doc: &mut Document,
    registered: &[Document],
) -> Result<()> {
    let src = &source.doc;
    if let Some(cp) = source.view.counterparty {
        rows::set(&mut doc.header, H.counterparty, cp);
    }
    if let Some(c) = source.view.contract {
        rows::set(&mut doc.header, H.contract, c);
    }
    if !derived::is_kept(&doc.header, H.supplier_date.name()) {
        let date = Value::String(src.date.to_string());
        derived::set_taken_value(&mut doc.header, H.supplier_date.name(), date);
    }
    let Some(left) = purchase_remainder(ctx, src, registered.to_vec())? else {
        return Ok(());
    };
    *doc.rows_mut(ROWS) = rows_for_advance(ctx, src, left.gross, left.vat)?;
    if doc.comment.trim().is_empty() {
        doc.comment = format!("За документом {}", ctx.repr(&src.id.to_string())?);
    }
    Ok(())
}
