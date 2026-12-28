//! `closing.settlementCount.fill {doc}`: the command «Заповнити за даними обліку» of the form «Інвентаризація розрахунків з контрагентами».
//! It adds the rows from the books and returns the document recalculated without saving it.

use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::usecase::{Access, DocInput, Rule, Target};
use serde::Serialize;

use crate::documents::settlement_count::{FILL_SETTLEMENT_COUNT, SettlementCount, fill_debts};

/// The document filled, recalculated, not saved (the shape of `doc.get`).
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[serde(transparent)]
pub struct FilledSettlementCount(pub Value);

pub struct SettlementCountFill;

impl Query for SettlementCountFill {
    const NAME: &'static str = FILL_SETTLEMENT_COUNT;
    /// A form command: it needs `EDIT` on the type of the document in the body, or `CREATE` for an
    /// unsaved one; a document that the body newly points to needs its `READ`.
    const ACCESS: Access =
        Access::document(DocAction::Edit, Target::Body("doc")).rule(Rule::New("doc"));
    const DESCRIPTION: &'static str =
        "Рядки акта інвентаризації розрахунків з боргів контрагентів на дату, без запису";
    /// A form command builds the document and stores nothing, so it is a read; the
    /// balances of every counterparty make it a computation.
    type Speed = SlowOnLargeData;
    type Input = DocInput;
    type Output = FilledSettlementCount;

    fn execute(&self, input: DocInput, ctx: &ReadCtx<'_>) -> Result<FilledSettlementCount> {
        input.run_read(|mut doc| {
            if doc.doc_type != SettlementCount::CODE {
                return Err(Error::field(
                    "doc.type",
                    "Заповнити боргами можна лише інвентаризацію розрахунків з контрагентами",
                ));
            }
            fill_debts(ctx, &mut doc)?;
            let doc = ctx.draft_recalc(doc, &[])?.0;
            module_sdk_ledger::actions::document_response(ctx, &doc).map(FilledSettlementCount)
        })
    }
}
