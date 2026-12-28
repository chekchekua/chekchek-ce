//! `closing.bankCount.fill {doc}`: the command «Заповнити рахунками» of the form «Інвентаризація коштів у банку».
//! It adds the rows from the books and returns the document recalculated without saving it.

use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::usecase::{Access, DocInput, Rule, Target};
use serde::Serialize;

use crate::documents::bank_count::{BankCount, FILL_BANK_COUNT, fill_accounts};

/// The document filled, recalculated, not saved (the shape of `doc.get`).
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[serde(transparent)]
pub struct FilledBankCount(pub Value);

pub struct BankCountFill;

impl Query for BankCountFill {
    const NAME: &'static str = FILL_BANK_COUNT;
    /// A form command: it needs `EDIT` on the type of the document in the body, or `CREATE` for an
    /// unsaved one; a document that the body newly points to needs its `READ`.
    const ACCESS: Access =
        Access::document(DocAction::Edit, Target::Body("doc")).rule(Rule::New("doc"));
    const DESCRIPTION: &'static str =
        "Рядки акта інвентаризації коштів у банку з рахунків організації, без запису";
    /// A form command builds the document and stores nothing, so it is a read; the
    /// balances of every account make it a computation.
    type Speed = SlowOnLargeData;
    type Input = DocInput;
    type Output = FilledBankCount;

    fn execute(&self, input: DocInput, ctx: &ReadCtx<'_>) -> Result<FilledBankCount> {
        input.run_read(|mut doc| {
            if doc.doc_type != BankCount::CODE {
                return Err(Error::field(
                    "doc.type",
                    "Заповнити рахунками можна лише інвентаризацію коштів у банку",
                ));
            }
            fill_accounts(ctx, &mut doc)?;
            let doc = ctx.draft_recalc(doc, &[])?.0;
            module_sdk_ledger::actions::document_response(ctx, &doc).map(FilledBankCount)
        })
    }
}
