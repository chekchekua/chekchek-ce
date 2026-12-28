//! `inventory.count.refresh {doc}` is a command of the inventory count form. It takes the current
//! book quantities of the warehouse into the rows of the count and returns the document
//! recalculated (not saved): the counted quantities and the list of the items stay.

use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::DocInput;
use module_sdk_ledger::usecase::{Access, Rule, Target};

use super::FilledDocument;
use module_sdk_ledger::typed::Kind;

use crate::documents::{InventoryCount, REFRESH_COUNT};

pub struct CountRefresh;

impl Query for CountRefresh {
    const NAME: &'static str = REFRESH_COUNT;
    /// A command of the form: needs `EDIT` on the document's type, or `CREATE` for an unsaved
    /// document. A document the body newly refers to needs its own `READ` (checked at the object
    /// stage).
    const ACCESS: Access =
        Access::document(DocAction::Edit, Target::Body("doc")).rule(Rule::New("doc"));
    const DESCRIPTION: &'static str =
        "Облікова кількість рядків інвентаризації за поточним обліком, без запису";
    /// A form command builds the document and stores nothing, so it is a read. It reads the
    /// balances of every item in the warehouse, which makes it a computation.
    type Speed = SlowOnLargeData;
    type Input = DocInput;
    type Output = FilledDocument;

    fn execute(&self, input: DocInput, ctx: &ReadCtx<'_>) -> Result<FilledDocument> {
        input.run_read(|doc| {
            if doc.doc_type != InventoryCount::CODE {
                return Err(Error::field(
                    "doc.type",
                    "Оновити облікову кількість можна лише в інвентаризації товарів",
                ));
            }
            // The recalculation of the document reads the books (`DocumentType::fill`).
            let doc = ctx.draft_recalc(doc, &[])?.0;
            module_sdk_ledger::actions::document_response(ctx, &doc).map(FilledDocument)
        })
    }
}
