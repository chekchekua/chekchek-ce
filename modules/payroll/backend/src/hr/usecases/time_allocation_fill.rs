//! `hr.timeAllocation.fill {doc}`: a command of the form «Облік часу за об'єктами витрат». It adds a
//! row for every employee whose hours worked by the posted timesheets of the month are not all
//! allocated yet. The document is returned recalculated, not saved.

use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::{Access, DocInput, Rule, Target};

use crate::hr::documents::time_allocation::fill::fill;
use crate::hr::documents::time_allocation::{FILL, TIME_ALLOCATION};

pub struct TimeAllocationFill;

impl Query for TimeAllocationFill {
    const NAME: &'static str = FILL;
    /// A command of the form: needs `EDIT` on the document in the body, or `CREATE` for a new one.
    const ACCESS: Access =
        Access::document(DocAction::Edit, Target::Body("doc")).rule(Rule::New("doc"));
    const DESCRIPTION: &'static str =
        "Нерозподілені години явки з табеля місяця — рядками обліку часу, без запису";
    const DETAILS: &'static str = "Заповнити облік часу за об'єктами витрат: для кожного працівника — рядок з годинами явки проведеного табеля місяця, яких ще не розподілено між об'єктами витрат і напрямами.";
    /// A form command builds the document and stores nothing, so it is a read. It is a computation
    /// because it reads the timesheets of every employee of the month.
    type Speed = SlowOnLargeData;
    type Input = DocInput;
    type Output = Value;

    fn execute(&self, input: DocInput, ctx: &ReadCtx<'_>) -> Result<Value> {
        input.run_read(|mut doc| {
            if doc.doc_type != TIME_ALLOCATION {
                return Err(Error::field(
                    "doc.type",
                    "Заповнити можна лише облік часу за об'єктами витрат",
                ));
            }
            fill(ctx, &mut doc)?;
            let doc = ctx.draft_recalc(doc, &[])?.0;
            module_sdk_ledger::actions::document_response(ctx, &doc)
        })
    }
}
