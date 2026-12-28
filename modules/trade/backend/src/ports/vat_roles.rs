//! The module's `module_sdk_ledger::ports::VatPostingRoles`: the role of a trade document's VAT
//! entry whose shape alone tells another role (`module_sdk_ledger::vat::role`).
//!
//! * «Відступлення права вимоги» in the role of the original buyer of an advance
//!   ([`crate::documents::claim_assignment::AssignmentRole::AdvanceAssignor`]): its compensating
//!   liabilities of пп. «а» п. 198.5 ПКУ, Дт 644 «постачальник» Кт 641 (ПДВ), have the shape of a
//!   decrease of the credit but are liabilities of the period of their date (line 4.1 / 4.2 of the
//!   return by the consolidated tax invoice of type 08); the tax credit of the supplier's tax
//!   invoice on the advance stays.

use module_sdk_ledger::gl::StoredGlEntry;
use module_sdk_ledger::ports::VatPostingRoles;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::vat::role::{SideKind, VatPosting, VatPostingRole};

use crate::documents::claim_assignment::{AssignmentRole, ClaimAssignmentHeader};
use crate::documents::codes::CLAIM_ASSIGNMENT;

/// The roles of the VAT entries of trade documents.
pub struct TradeVatRoles;

impl VatPostingRoles for TradeVatRoles {
    fn role(
        &self,
        ctx: &dyn PostingReads,
        doc: Option<&Document>,
        e: &StoredGlEntry,
    ) -> Result<Option<VatPosting>> {
        let Some(d) = doc else {
            return Ok(None);
        };
        if d.doc_type != CLAIM_ASSIGNMENT
            || d.header.read(ClaimAssignmentHeader::F.role)?
                != Some(AssignmentRole::AdvanceAssignor)
        {
            return Ok(None);
        }
        let tax = module_sdk_ledger::vat::liability::vat_tax_id(ctx)?;
        let g = &e.entry;
        let dr = SideKind::of(&g.dr, g.dr_sub[0].as_deref(), tax.as_deref());
        let cr = SideKind::of(&g.cr, g.cr_sub[0].as_deref(), tax.as_deref());
        Ok(match (dr, cr) {
            (SideKind::Credit644, SideKind::Vat641) => {
                Some(VatPosting::new(VatPostingRole::Liability, e.moment.date))
            }
            _ => None,
        })
    }
}

/// Provides the port.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn VatPostingRoles>(TradeVatRoles);
}
