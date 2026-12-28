//! The provider of `module_sdk_ledger::ports::WageStructure`: the wages on 23 beyond the basic wage, by
//! the kinds of the accruals.

use std::collections::BTreeMap;

use module_sdk_ledger::gl::CarriedSide;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::ports::WageStructure;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

/// The composition of the wages by the kinds of the accruals.
pub struct WageStructurePort;

impl WageStructure for WageStructurePort {
    fn beyond_basic(
        &self,
        ctx: &dyn PostingReads,
        org: Ref<Organization>,
        period: Period,
    ) -> Result<BTreeMap<CarriedSide, Amount>> {
        crate::payroll::wages_beyond_basic(ctx, &org.id(), period)
    }
}
