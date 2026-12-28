//! The provider of [`module_sdk_ledger::ports::UnassignedCosts`]: the option of the accounting
//! policy that the step `closing.services_cost` follows, for the closing steps of the cost
//! accounting.

use module_sdk_ledger::ports::UnassignedCosts;
use module_sdk_ledger::prelude::*;

use crate::model::policy::{ClosingPolicy, UnassignedServiceCosts};

struct PolicyOption;

impl UnassignedCosts for PolicyOption {
    fn stay_in_progress(&self, ctx: &dyn PostingReads, org: &Id, at: Date) -> Result<bool> {
        let policy = ClosingPolicy::from_policy(&ctx.policy(org, at)?)?;
        Ok(policy.unassigned_service_costs == UnassignedServiceCosts::KeepAsWip)
    }
}

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn UnassignedCosts>(PolicyOption);
}
