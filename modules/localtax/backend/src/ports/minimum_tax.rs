//! The provider of `module_sdk_ledger::ports::MinimumTaxLiability`: the МПЗ of the organization's
//! agricultural plots for the returns of the profit tax and of the single tax.

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::ports::{MinimumTaxLiability, MinimumTaxYear};
use module_sdk_ledger::prelude::*;

use crate::queries::minimum_tax;

pub struct Liability;

impl MinimumTaxLiability for Liability {
    fn year(&self, ctx: &dyn PostingReads, org: &Id, year: Year) -> Result<Option<MinimumTaxYear>> {
        minimum_tax::of_year(ctx, org, year)
    }

    fn posted_increase(
        &self,
        ctx: &dyn BoundedReads,
        org: &Id,
        year: Year,
    ) -> Result<Option<Amount>> {
        minimum_tax::posted_increase(ctx, org, year)
    }
}
