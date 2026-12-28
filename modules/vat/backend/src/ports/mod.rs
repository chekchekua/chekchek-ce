//! The ports the module provides, so that other modules do not depend on this crate or name its
//! documents and methods: the VAT return of a month (`module_sdk_ledger::ports::VatReturn`), for
//! the closing module to show the declaration; the issued tax invoices with their state in ЄРПН
//! (`module_sdk_ledger::ports::IssuedTaxInvoices`), for the journal of the Z-reports of retail; the
//! supplier's tax invoices of a purchase (`module_sdk_ledger::ports::PurchaseTaxInvoices`), for a
//! return to the supplier; the roles of the VAT entries of the tax documents
//! (`module_sdk_ledger::ports::VatPostingRoles`); whether a tax invoice of type 14 may be drawn
//! up on a document (`module_sdk_ledger::ports::ReverseChargeStatus`); and what becomes of a return of
//! the month of the registration filed apart (`module_sdk_ledger::tax_profile::FirstMonthReturn`),
//! for the return periods of the core.

mod first_month;
mod reverse_charge;
mod tax_invoices;
mod vat_return;
mod vat_roles;

use module_sdk_ledger::ModuleBuilder;

pub use first_month::FiledFirstMonth;
pub use reverse_charge::ReverseChargeRefusal;
pub use tax_invoices::{SupplierTaxInvoices, TaxInvoices};
pub use vat_return::Declarations;
pub use vat_roles::TaxDocumentRoles;

/// Provides the module's ports.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn module_sdk_ledger::ports::VatReturn>(Declarations);
    m.contribute::<dyn module_sdk_ledger::ports::IssuedTaxInvoices>(TaxInvoices);
    m.contribute::<dyn module_sdk_ledger::ports::PurchaseTaxInvoices>(SupplierTaxInvoices);
    // Provides the roles of the VAT entries of the tax documents.
    m.contribute::<dyn module_sdk_ledger::ports::VatPostingRoles>(TaxDocumentRoles);
    // Provides the refusal of the tax invoice of type 14 for the warning of a purchase.
    m.contribute::<dyn module_sdk_ledger::ports::ReverseChargeStatus>(ReverseChargeRefusal);
    // Provides the way of a month of the registration filed apart from the first period.
    m.contribute::<dyn module_sdk_ledger::tax_profile::FirstMonthReturn>(FiledFirstMonth);
}
