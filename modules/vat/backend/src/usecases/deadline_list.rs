//! `vat.deadline.list {org, from, to}`: the deadlines for registering tax invoices and adjustments
//! in the ЄРПН (п. 201.10 ПКУ), earliest first. The lines are read ready-made, from a memoized read
//! of the window (`deadline_lines`, M3 Memo); they are computed only when they need recomputing.

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;
use module_sdk_ledger::usecase::OutputSchema;

use crate::invoices::registers::erpn::deadline_lines::deadline_lines;
use crate::invoices::registers::erpn::status_lines::StatusLine;

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct DeadlinesInput {
        org: ["required", "uuid"],
        from: ["required", "date"],
        to: ["required", "date"],
    }
}

pub struct DeadlineList;

impl Query for DeadlineList {
    const NAME: &'static str = "vat.deadline.list";
    /// The method of the processor «Строки реєстрації» (its card on the dashboard calls it too):
    /// `VIEW`.
    const ACCESS: Access = Access::processor("vat.deadline.list", ProcAction::View);
    const DESCRIPTION: &'static str = "Граничні строки реєстрації ПН / РК";
    /// No such organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    /// The remembered lines first; a computation only when they must be computed again.
    type Speed = module_sdk_ledger::usecase::FastOrComputes;
    type Input = DeadlinesInput;
    type Output = Vec<StatusLine>;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn output() -> Option<OutputSchema> {
        Some(OutputSchema::table(
            "",
            "Строки реєстрації ПН / РК",
            super::erpn_status_list::status_line_columns(),
        ))
    }

    fn execute<'c>(
        &self,
        input: DeadlinesInput,
        phase: &'c module_sdk_ledger::usecase::Phase<'c>,
    ) -> Result<module_sdk_ledger::usecase::FastOrComputesAnswer<Vec<StatusLine>>> {
        module_sdk_ledger::verdict::escalation::fast_or_computes(phase, |ctx| {
            super::require_org(ctx, &input.org)?;
            if input.from > input.to {
                return Err(Error::field("from", "Початок періоду пізніший за кінець"));
            }
            let mut lines = deadline_lines(ctx, &input.org, *input.from, *input.to)?;
            lines.sort_by(|a, b| {
                a.deadline
                    .cmp(&b.deadline)
                    .then(a.date.cmp(&b.date))
                    .then(a.number.cmp(&b.number))
            });
            Ok(lines)
        })
    }
}
