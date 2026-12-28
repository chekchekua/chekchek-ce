//! `cash.bankStatement.preview {org, bankAccount, content, format?}` — reads a bank statement
//! (1CClientBankExchange in CP1251, UTF-8 or CP866, base64) and matches its lines with
//! counterparties, contracts, invoices, taxes and own accounts; nothing is saved.

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;

use crate::statement::output::ParsedStatement;
use crate::statement::{StatementParams, parse_statement};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct StatementInput {
        org: ["required", "uuid"],
        bankAccount: ["required", "uuid"],
        content: ["required", "string"],
        format: ["trim", {"default": "1c"}, "string"],
        createDrafts: [{"default": true}, "boolean"],
        post: [{"default": false}, "boolean"],
        createCounterparties: [{"default": false}, "boolean"],
    }
}

impl StatementInput {
    /// The params of the statement functions.
    pub fn params(self) -> StatementParams {
        StatementParams {
            org: *self.org,
            bank_account: *self.bank_account,
            content: self.content,
            format: self.format,
            create_drafts: self.create_drafts,
            post: self.post,
            create_counterparties: self.create_counterparties,
        }
    }
}

pub struct BankStatementPreview;

impl Query for BankStatementPreview {
    const NAME: &'static str = "cash.bankStatement.preview";
    /// A method of the processor «Імпорт банківської виписки»: it writes nothing, so it needs only
    /// `VIEW`.
    const ACCESS: Access = Access::processor("cash.import", ProcAction::View);
    const DESCRIPTION: &'static str =
        "Розбір банківської виписки (1CClientBankExchange, CP1251/UTF-8) зі зіставленням рядків";
    const WORKFLOW: module_sdk_ledger::usecase::Workflow = module_sdk_ledger::usecase::Workflow {
        next: &["cash.bankStatement.import"],
        ..module_sdk_ledger::usecase::Workflow::NONE
    };
    const LABELS: &'static [(&'static str, &'static str)] = super::STATEMENT_LABELS;
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = StatementInput;
    type Output = ParsedStatement;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: StatementInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<ParsedStatement> {
        parse_statement(ctx, &input.params())
    }
}
