//! `vat.deadlineTotals.get {org, from, to}`: totals of the registration deadlines of tax invoices
//! and adjustments (`vat.deadline.list` with the same input): the penalties for late registration
//! and the sums with the sign of an adjustment. It adds up the lines that the list reads ready-made
//! (`deadline_lines`, M3 Memo).

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;

use crate::invoices::registers::erpn::deadline_lines::deadline_lines;
use crate::invoices::registers::erpn::status_lines::PeriodTotals;

use super::DeadlinesInput;

pub struct DeadlineTotalsGet;

impl Query for DeadlineTotalsGet {
    const NAME: &'static str = "vat.deadlineTotals.get";
    /// A method of the processor «Строки реєстрації»: `VIEW`, like its list.
    const ACCESS: Access = Access::processor("vat.deadline.list", ProcAction::View);
    const DESCRIPTION: &'static str =
        "Підсумки строків реєстрації ПН / РК: штрафи за несвоєчасну реєстрацію, сума з ПДВ і ПДВ";
    /// No such organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    /// The remembered lines of the list first; a computation only when they must be computed
    /// again.
    type Speed = module_sdk_ledger::usecase::FastOrComputes;
    type Input = DeadlinesInput;
    type Output = PeriodTotals;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute<'c>(
        &self,
        input: DeadlinesInput,
        phase: &'c module_sdk_ledger::usecase::Phase<'c>,
    ) -> Result<module_sdk_ledger::usecase::FastOrComputesAnswer<PeriodTotals>> {
        module_sdk_ledger::verdict::escalation::fast_or_computes(phase, |ctx| {
            super::require_org(ctx, &input.org)?;
            if input.from > input.to {
                return Err(Error::field("from", "Початок періоду пізніший за кінець"));
            }
            let lines = deadline_lines(ctx, &input.org, *input.from, *input.to)?;
            Ok(PeriodTotals::of_lines(&lines))
        })
    }
}
