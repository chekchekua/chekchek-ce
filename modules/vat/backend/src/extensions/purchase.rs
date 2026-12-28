//! Adds «Вхідні податкові накладні» to the related objects of every purchase from a supplier
//! (`Cap::Supply(Supplier)`, the extension `ByCap<SupplySupplierDeal>`). The field «Документ
//! надходження» of an incoming tax invoice references any purchase (the receipt of goods, of
//! non-current assets and the rest), so the related object that the build derives from a reference
//! to one document type misses it; the module grants it to every type with the capability. No
//! fields.

use module_sdk_ledger::caps::refs::SupplySupplierDeal;
use module_sdk_ledger::extension::{ExtDecl, Extension};
use module_sdk_ledger::meta::RelatedMeta;
use module_sdk_ledger::typed::{ByCap, Kind, NoFields, NoTables};

use crate::invoices::documents::incoming_tax_invoice::{
    IncomingTaxInvoice, IncomingTaxInvoiceHeader,
};

/// The incoming tax invoices registered by a purchase; no fields.
pub struct IncomingInvoicesOfPurchase;

impl Extension for IncomingInvoicesOfPurchase {
    type On = ByCap<SupplySupplierDeal>;
    type Fields = NoFields;
    type Tables = NoTables;

    fn declare(d: &mut ExtDecl<'_, Self>) {
        // An empty label takes the plural of the type («Вхідні податкові накладні»).
        d.related(RelatedMeta::document(
            IncomingTaxInvoice::CODE,
            IncomingTaxInvoiceHeader::F.purchase.name(),
            "",
        ));
    }
}
