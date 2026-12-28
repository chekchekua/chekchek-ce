//! [`StatusActivities`]: the kinds of activity by the documents «Податковий статус».

use module_sdk_ledger::core_catalogs::ActivityRow;
use module_sdk_ledger::ports::StatusActivities;
use module_sdk_ledger::prelude::*;

use crate::model::status::Timeline;

/// The activities of the timeline of the statuses.
pub(super) struct ActivitiesOfStatus;

impl StatusActivities for ActivitiesOfStatus {
    fn activities_on(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: &Id,
        on: Date,
    ) -> Result<Vec<ActivityRow>> {
        let timeline = Timeline::load(ctx, org)?;
        let named = timeline
            .records
            .iter()
            .rfind(|s| s.valid_from <= on && !s.kveds.is_empty());
        let Some(status) = named else {
            return Ok(Vec::new());
        };

        // A status may leave the main activity unmarked: it is the first one then.
        let marked = status.kveds.iter().any(|(_, main)| *main);
        Ok(status
            .kveds
            .iter()
            .enumerate()
            .map(|(i, (kved, main))| ActivityRow {
                kved: *kved,
                main: if marked { *main } else { i == 0 },
            })
            .collect())
    }
}
