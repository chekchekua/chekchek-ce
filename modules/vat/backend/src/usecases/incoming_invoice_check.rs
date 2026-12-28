//! `vat.incomingInvoice.check {org, files: [{fileName, base64, registrationDate?}],
//! registrationDate?, post?, createCounterparties?}`: shows what `vat.incomingInvoice.import` of
//! the same files would do, without writing anything. It returns a row per document in the files
//! (one file, several files, a ZIP) with its form, number, date, seller and sums; the counterparty
//! found by the seller's ІПН (or proposed from the file's data); the linked purchase or the
//! purchases offered; and the outcome: «Буде створено», already registered, waiting for a
//! counterparty or a date, or errors ([`crate::invoices::import`]).

use crate::invoices::documents::IncomingTaxInvoice;
use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::{Access, ErrorCode};

use super::incoming_invoice_import::{IncomingImportInput, LABELS};
use crate::invoices::import::{self, CheckResult};

pub struct IncomingInvoiceCheck;

impl Query for IncomingInvoiceCheck {
    const NAME: &'static str = "vat.incomingInvoice.check";
    /// The import check needs the same access as the import: `CREATE` on the type.
    const ACCESS: Access = Access::doc::<IncomingTaxInvoice>(DocAction::Create);
    const DESCRIPTION: &'static str = "Перевірка XML вхідних ПН і РК перед імпортом: рядки файлів, контрагент, надходження і що буде створено, без запису";
    const LABELS: &'static [(&'static str, &'static str)] = LABELS;
    /// No such organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    const WORKFLOW: module_sdk_ledger::usecase::Workflow = module_sdk_ledger::usecase::Workflow {
        next: &["vat.incomingInvoice.import"],
        ..module_sdk_ledger::usecase::Workflow::NONE
    };
    /// The registered documents of the seller, its purchases of a window and the registrations
    /// that took them: a computation.
    type Speed = SlowOnLargeData;
    type Input = IncomingImportInput;
    type Output = CheckResult;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(&self, input: IncomingImportInput, ctx: &ReadCtx<'_>) -> Result<CheckResult> {
        let (files, opts) = input.parts()?;
        import::check(ctx, &input.org, &files, &opts)
    }
}
