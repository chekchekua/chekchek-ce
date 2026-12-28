//! `module_sdk_ledger::ports::LeasedAssets` by the cards of the contracts: the objects of the
//! finance leases in which the organization is the lessee.

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::ports::LeasedAssets;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use crate::model::contract;
use crate::model::fin_kind::FinKind;

/// The provider of the port.
pub struct LeasedObjects;

impl LeasedAssets for LeasedObjects {
    fn under_finance_lease(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        to: Date,
    ) -> Result<Vec<Ref<FixedAsset>>> {
        let mut out: Vec<Ref<FixedAsset>> = Vec::new();
        for c in contract::of_org(ctx, org)? {
            if c.kind != FinKind::LeaseInFinance || c.terms.start.is_none_or(|s| s > to) {
                continue;
            }
            if let Some(asset) = c.terms.asset
                && !out.contains(&asset)
            {
                out.push(asset);
            }
        }
        Ok(out)
    }
}
