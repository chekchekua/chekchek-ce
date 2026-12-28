//! `localtax.minimumTaxCalc.fill {doc}` — a command of the form of the minimum tax calculation:
//! fills the plots from their cards and the taxes from the payments of the year and returns the
//! document recalculated (not saved).

use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::{DocInput, ErrorCode};
use module_sdk_ledger::usecase::{Rule, Target};
use schemars::JsonSchema;
use serde::Serialize;

use crate::documents::MINIMUM_TAX_DOC;
use crate::documents::minimum_tax_calc::{FILL_COMMAND, fill::fill_document};

/// The document recalculated and not saved, as `doc.get` returns it: the metadata of its type
/// describe the body.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(transparent)]
#[schemars(rename = "LocalTaxFilledDocument")]
pub struct FilledDocument(pub Value);

pub struct MinimumTaxCalcFill;

impl Query for MinimumTaxCalcFill {
    const NAME: &'static str = FILL_COMMAND;
    /// A command of the form: needs `EDIT` on the document's type, or `CREATE` for an unsaved
    /// document.
    const ACCESS: Access =
        Access::document(DocAction::Edit, Target::Body("doc")).rule(Rule::New("doc"));
    const DESCRIPTION: &'static str = "Ділянки й сплачені податки розрахунку мінімального податкового зобов'язання з даних обліку, без запису";
    /// A document of another type or a plot that cannot be calculated (1006); no such organization
    /// (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound, ErrorCode::Business];
    type Speed = SlowOnLargeData;
    type Input = DocInput;
    type Output = FilledDocument;

    fn execute(&self, input: DocInput, ctx: &ReadCtx<'_>) -> Result<FilledDocument> {
        input.fill_read(ctx, FILL_COMMAND, |mut doc| {
            if doc.doc_type != MINIMUM_TAX_DOC {
                return Err(Error::field(
                    "doc.type",
                    "Заповнити за даними обліку тут можна лише розрахунок мінімального податкового зобов'язання",
                ));
            }
            fill_document(ctx, &mut doc)?;
            let doc = ctx.draft_recalc(doc, &[])?.0;
            module_sdk_ledger::actions::document_response(ctx, &doc).map(FilledDocument)
        })
    }
}
