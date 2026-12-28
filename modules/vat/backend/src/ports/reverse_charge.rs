//! The state of the tax invoice of type 14 for a document of a nonresident's services
//! (`module_sdk_ledger::ports::ReverseChargeStatus`): the refusal of the «На підставі» menu
//! ([`crate::invoices::documents::reverse_charge_refusal`]), for the warning of a purchase in
//! another module.

use module_sdk_ledger::prelude::*;

/// The provider of `module_sdk_ledger::ports::ReverseChargeStatus`.
pub struct ReverseChargeRefusal;

impl module_sdk_ledger::ports::ReverseChargeStatus for ReverseChargeRefusal {
    fn refusal(&self, ctx: &dyn PostingReads, src: &Document) -> Result<Option<String>> {
        crate::invoices::documents::reverse_charge_refusal(ctx, src)
    }
}
