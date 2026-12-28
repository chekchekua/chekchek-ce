//! The invariants of «Рахунок постачальника», checked on its structure
//! (`module_sdk_ledger::typed::DocInvariants`): the rows, their amounts and items, the number the
//! supplier gave the invoice, and the contract.

use module_sdk_ledger::PostingReads;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocDraft, DocInvariants};

use super::model::{SupplierInvoice, SupplierInvoiceHeader, SupplierInvoiceTables};
use crate::documents::common::{Side, check_lines, collect, load_deal, no_rows};

/// Read as a draft: its errors are reported together with the generic ones.
impl DocInvariants for SupplierInvoice {
    type Reading = DocDraft<SupplierInvoice>;

    // Invariants run when the document is saved or posted (Phase::Commit), with posting reads.
    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let (t, date) = (SupplierInvoiceTables::F, doc.doc.date);
        if doc.tables.goods.is_empty() && doc.tables.services.is_empty() {
            errors.push(no_rows(t.goods, true));
        }
        check_lines(ctx, date, t.goods, &doc.tables.goods, errors)?;
        check_lines(ctx, date, t.services, &doc.tables.services, errors)?;
        let h = SupplierInvoiceHeader::F;
        collect(
            errors,
            load_deal(
                ctx,
                &doc.doc,
                Side::Supplier,
                h.counterparty.name(),
                h.contract.name(),
            ),
        )?;
        Ok(())
    }
}
