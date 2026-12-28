//! `cash.bankStatement.import {org, bankAccount, content, format?, createDrafts?, post?,
//! createCounterparties?}` — creates draft documents for the recognized lines of a statement
//! (posts them with `post`); lines imported before are skipped with a link to their document.

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::{Access, DryRun};

use super::bank_statement_preview::StatementInput;
use crate::statement::import_statement;
use crate::statement::output::{ImportedStatement, StatementImported};

pub struct BankStatementImport;

impl Command for BankStatementImport {
    const NAME: &'static str = "cash.bankStatement.import";
    /// The method of the processor «Імпорт банківської виписки» that writes the documents: `RUN`.
    const ACCESS: Access = Access::processor("cash.import", ProcAction::Run);
    const DESCRIPTION: &'static str =
        "Імпорт банківської виписки: чернетки документів за розпізнаними рядками";
    const WORKFLOW: module_sdk_ledger::usecase::Workflow = module_sdk_ledger::usecase::Workflow {
        preview: Some("cash.bankStatement.preview"),
        ..module_sdk_ledger::usecase::Workflow::NONE
    };
    const LABELS: &'static [(&'static str, &'static str)] = super::STATEMENT_LABELS;
    type Input = StatementInput;
    /// It saves (and posts with `post`) the documents of the lines.
    const EFFECT: WriteEffect = WriteEffect::Ledger;
    const DRY_RUN: DryRun = DryRun::Person;
    /// The receipt: the documents created and posted, the lines skipped and failed;
    /// what the lines were recognized as is `cash.bankStatement.preview`.
    type Output = StatementImported;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<ImportedStatement>()
    }

    fn execute(&self, input: StatementInput, ctx: &mut WriteCtx<'_>) -> Result<StatementImported> {
        import_statement(ctx, &input.params())
    }

    fn respond(&self, done: &StatementImported, _ctx: &dyn InteractiveReads) -> Result<Value> {
        Ok(serde_json::to_value(done.result()?)?)
    }
}
