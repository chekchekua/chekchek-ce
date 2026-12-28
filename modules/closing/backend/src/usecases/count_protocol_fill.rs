//! `closing.countProtocol.fill {doc}`: the command «Заповнити інвентаризаціями» of the form «Протокол інвентаризаційної комісії».
//! It adds the rows from the books and returns the document recalculated without saving it.

use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::usecase::{Access, DocInput, Rule, Target};
use serde::Serialize;

use crate::documents::count_protocol::{CountProtocol, FILL_PROTOCOL, fill_counts};

/// The document filled, recalculated, not saved (the shape of `doc.get`).
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[serde(transparent)]
pub struct FilledCountProtocol(pub Value);

pub struct CountProtocolFill;

impl Query for CountProtocolFill {
    const NAME: &'static str = FILL_PROTOCOL;
    /// A form command: it needs `EDIT` on the type of the document in the body, or `CREATE` for an
    /// unsaved one; a document that the body newly points to needs its `READ`.
    const ACCESS: Access =
        Access::document(DocAction::Edit, Target::Body("doc")).rule(Rule::New("doc"));
    const DESCRIPTION: &'static str =
        "Рядки протоколу інвентаризаційної комісії з інвентаризацій строку, без запису";
    /// A form command builds the document and stores nothing, so it is a read; the
    /// counts of every module make it a computation.
    type Speed = SlowOnLargeData;
    type Input = DocInput;
    type Output = FilledCountProtocol;

    fn execute(&self, input: DocInput, ctx: &ReadCtx<'_>) -> Result<FilledCountProtocol> {
        input.run_read(|mut doc| {
            if doc.doc_type != CountProtocol::CODE {
                return Err(Error::field(
                    "doc.type",
                    "Заповнити інвентаризаціями можна лише протокол інвентаризаційної комісії",
                ));
            }
            fill_counts(ctx, &mut doc)?;
            let doc = ctx.draft_recalc(doc, &[])?.0;
            module_sdk_ledger::actions::document_response(ctx, &doc).map(FilledCountProtocol)
        })
    }
}
