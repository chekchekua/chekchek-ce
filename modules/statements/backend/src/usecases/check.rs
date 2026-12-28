//! `statements.check {org, from, to}`: the control relations of the financial statements for a
//! period (НП(С)БО 1: the balance sheet balances, the result in form 2 matches the equity
//! movement…).

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use serde::Serialize;

use crate::closing::statement_checks::statement_checks;

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct CheckInput {
        org: ["required", "uuid"],
        from: ["required", "date"],
        to: ["required", "date"],
    }
}

/// The control relations of the period.
#[derive(Debug, Serialize, schemars::JsonSchema)]
#[schemars(rename = "StatementsChecks")]
pub struct CheckOutput {
    /// Diagnostics of the closing (`code`, `severity`, `message`, `cause`, `fix`, `link`).
    pub checks: Vec<Diagnostic>,
}

pub struct Check;

impl Query for Check {
    const NAME: &'static str = "statements.check";
    /// A method of the screen «Фінансова звітність: комплект і затвердження». It writes nothing, so
    /// it needs `VIEW` on the processor.
    const ACCESS: Access = Access::processor("statements.packageScreen", ProcAction::View);
    const DESCRIPTION: &'static str = "Контрольні співвідношення фінзвітності за період";
    const WORKFLOW: module_sdk_ledger::usecase::Workflow = module_sdk_ledger::usecase::Workflow {
        requires: &["statements.package.get"],
        next: &["statements.approve"],
        ..module_sdk_ledger::usecase::Workflow::NONE
    };
    type Speed = module_sdk_ledger::usecase::SlowOnLargeData;
    type Input = CheckInput;
    type Output = CheckOutput;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: CheckInput,
        ctx: &module_sdk_ledger::ReadCtx<'_>,
    ) -> Result<CheckOutput> {
        if input.from > input.to {
            return Err(Error::field("from", "Початок періоду пізніший за кінець"));
        }
        super::require_org(ctx, &input.org)?;
        Ok(CheckOutput {
            checks: statement_checks(ctx, &input.org, *input.from, *input.to)?,
        })
    }
}
