//! `assets.count.fill {doc}` is a command of the form «Інвентаризація необоротних активів». It adds
//! the assets on the books and returns the document recalculated (not saved).

use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::usecase::DocInput;
use module_sdk_ledger::usecase::{Access, Rule, Target};

use super::FilledDocument;
use crate::documents::{AssetCount, FILL_COUNT, fill_count};

pub struct CountFill;

impl Query for CountFill {
    const NAME: &'static str = FILL_COUNT;
    /// A command of the form: needs `EDIT` on the document's type, or `CREATE` for an unsaved
    /// document.
    const ACCESS: Access =
        Access::document(DocAction::Edit, Target::Body("doc")).rule(Rule::New("doc"));
    const DESCRIPTION: &'static str =
        "Рядки інвентаризації необоротних активів за даними обліку, без запису";
    /// Reads the balances and the place of every asset on the books.
    type Speed = SlowOnLargeData;
    type Input = DocInput;
    type Output = FilledDocument;

    fn execute(&self, input: DocInput, ctx: &ReadCtx<'_>) -> Result<FilledDocument> {
        input.run_read(|mut doc| {
            if doc.doc_type != AssetCount::CODE {
                return Err(Error::field(
                    "doc.type",
                    "Заповнити за даними обліку можна лише інвентаризацію необоротних активів",
                ));
            }
            fill_count(ctx, &mut doc)?;
            let doc = ctx.draft_recalc(doc, &[])?.0;
            module_sdk_ledger::actions::document_response(ctx, &doc).map(FilledDocument)
        })
    }
}
