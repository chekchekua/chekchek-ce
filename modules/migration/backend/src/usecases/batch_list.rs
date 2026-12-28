//! `migration.batch.list {org}` returns the migration journal of an organization, newest first:
//! when, who, the date of the balances, the files (name, size, SHA-256), the summary and the
//! documents.

use module_sdk_ledger::access::ProcAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;

use crate::access::PROCESSOR;

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct BatchesInput {
        org: ["required", "uuid"],
    }
}

/// The migration journal of an organization, newest first.
#[derive(Debug, Clone, serde::Serialize, schemars::JsonSchema)]
#[schemars(rename = "MigrationBatches")]
pub struct BatchList {
    pub items: Vec<crate::batches::Batch>,
}

pub struct MigrationBatchList;

impl Query for MigrationBatchList {
    const NAME: &'static str = "migration.batch.list";
    const DESCRIPTION: &'static str = "Журнал перенесень організації";
    /// The migration journal on the processor's screen takes its `VIEW`.
    const ACCESS: Access = Access::processor(PROCESSOR, ProcAction::View);
    type Speed = module_sdk_ledger::usecase::Fast;
    type Input = BatchesInput;
    type Output = BatchList;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: BatchesInput,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
    ) -> Result<BatchList> {
        crate::run::organization(ctx, &input.org)?;
        Ok(BatchList {
            items: crate::batches::list(ctx, &input.org)?,
        })
    }
}
