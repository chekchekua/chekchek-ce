//! «Рахунок постачальника» (`trade.supplier_invoice`): the mirror of «Рахунок покупцю». It records
//! no operation and makes no entries (Закон № 996-XIV ст. 1, ст. 9 ч. 1); our payments and the
//! purchase are entered on its basis. A payment that names the invoice is the payment (the advance)
//! of this invoice, so it does not settle an earlier debt under the contract
//! (`module_sdk_ledger::settlements`), and the first event of the tax credit is the money paid
//! (п. 198.2 ПКУ).

mod invariants;
pub mod model;

/// Print forms of the document.
pub mod print {
    pub mod payment_request;
}

use module_sdk_ledger::caps::VatSide;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::{BoundedReads, InteractiveReads};

use super::codes::SUPPLIER_INVOICE;
use super::common::{GOODS, SERVICES, due_date_state, forced_vat_mode_states, recalc_tables};
use super::model::TradeTotals;
pub use model::{SupplierInvoice, SupplierInvoiceHeader, SupplierInvoiceTables};

/// Registers the document type.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(SupplierInvoiceType)
        .typed::<SupplierInvoice>()
        .invariants();
}

/// «Рахунок постачальника» — see the module documentation.
pub struct SupplierInvoiceType;

impl DocumentType for SupplierInvoiceType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            SUPPLIER_INVOICE,
            "Рахунок постачальника",
            "Рахунки постачальників",
        )
        .total_labels(&TradeTotals::LABELS)
        .capability(Cap::SupplierInvoiceForPayment)
        .capability(Cap::VatSide(VatSide::SUPPLIER))
        .number_prefix("РПС-")
        .printable()
        .not_postable()
        .header_of::<SupplierInvoiceHeader>()
        .facet("Податки", &["vatMode"])
        .facet("Розрахунки", &["currency", "currencyRate"])
        .tables_of::<SupplierInvoiceTables>()
        .totals_of::<TradeTotals>()
    }

    fn fill(&self, ctx: &dyn InteractiveReads, doc: &mut Document) -> Result<()> {
        recalc_tables(ctx, doc, &[GOODS, SERVICES])
    }

    /// Shows the contract's term under a blank «Оплатити до», and the mode of the prices that the
    /// supplier forces.
    fn view(&self, ctx: &dyn BoundedReads, doc: &Document, out: &mut DocView) -> Result<()> {
        out.states(forced_vat_mode_states(ctx, doc)?);
        out.states(due_date_state(ctx, doc)?);
        Ok(())
    }
}
