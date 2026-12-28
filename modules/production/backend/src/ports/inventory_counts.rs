//! The work in progress of the counts before the annual statements
//! (`module_sdk_ledger::ports::InventoryCounts`; Положення про інвентаризацію № 879, розд. I п. 10):
//! 23 as a whole in the months the module keeps it, and the posted counts of it.

use module_sdk_ledger::acc;
use module_sdk_ledger::ports::{CountObject, CountRecord, InventoryCounts, OverheadDistributor};
use module_sdk_ledger::prelude::*;

use super::ProductionOverhead;
use crate::documents::wip_count::WIP_COUNT;

/// [`InventoryCounts`] of the work in progress.
pub struct WorkInProgressCounts;

impl InventoryCounts for WorkInProgressCounts {
    fn objects(&self, ctx: &dyn PostingReads, org: &Id, at: Date) -> Result<Vec<CountObject>> {
        // Otherwise the closing module counts the unfinished services of 23.
        if !ProductionOverhead.distributes_overhead(ctx, org, at)? {
            return Ok(Vec::new());
        }
        let left = ctx.account_net(
            org,
            &AccountQuery::new(acc::PRODUCTION.code()),
            MomentBound::end_of_day(at),
        )?;
        Ok((!left.is_zero())
            .then(CountObject::work_in_progress)
            .into_iter()
            .collect())
    }

    fn counts(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        from: Date,
        to: Date,
    ) -> Result<Vec<CountRecord>> {
        let docs = ctx.all_documents(&DocFilter {
            org: Some(*org),
            types: Some(vec![WIP_COUNT.to_string()]),
            from: Some(from),
            to: Some(to),
            status: Some(DocStatus::Posted),
            include_deleted: Some(false),
            ..Default::default()
        })?;
        Ok(docs
            .into_iter()
            .map(|doc| {
                CountRecord::without_difference(
                    doc.id,
                    doc.date,
                    vec![CountObject::work_in_progress()],
                )
            })
            .collect())
    }
}
