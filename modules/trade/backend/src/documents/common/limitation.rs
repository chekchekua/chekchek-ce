//! The limitation period of a debt for the checks of a document (ЦКУ ст. 257).

use module_sdk_ledger::prelude::*;

use crate::documents::debt_acknowledgement::confirmed_acknowledgements;
use crate::domain::limitation::DebtPart;
use crate::rules::offset_within_limitation::{DebtOf, LIMITATION_YEARS, Limitation, debt_parts};

/// The limitation period on `on` by the policy of `org`; `None` when the norm of its length is not
/// set for the date.
pub(crate) fn limitation_on(
    read: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    on: Date,
) -> Result<Option<Limitation>> {
    let Some((years, _)) = LIMITATION_YEARS.version(read, on)? else {
        return Ok(None);
    };
    Limitation::of(read, org, on, years).map(Some)
}

/// The parts of a debt, the period of each begun anew by the acknowledgements confirmed by `on`. An
/// advance has none: «Визнання боргу» is about a debt for what was supplied.
pub(crate) fn restarted_parts(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    period: &Limitation,
    debt: &DebtOf,
    on: Date,
) -> Result<Vec<DebtPart>> {
    let parts = debt_parts(ctx, debt)?
        .into_iter()
        .map(|(due, amount)| DebtPart::due(due, amount))
        .collect();
    let acks = if debt.advance {
        Vec::new()
    } else {
        confirmed_acknowledgements(
            ctx,
            &debt.org,
            debt.side,
            debt.counterparty,
            debt.contract,
            on,
        )?
    };
    Ok(period.restarted(parts, &acks))
}
