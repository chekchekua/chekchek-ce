//! The minimum tax liability (МПЗ) of a payer of the single tax: what the declaration for the year
//! takes from the module of the local taxes, which keeps the agricultural plots and the calculation
//! (`module_sdk_ledger::ports::MinimumTaxLiability`). Without that module there are no plots and no
//! liability.

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::kernel::{OnDate, Year};
use module_sdk_ledger::ports::{MinimumTaxLiability, MinimumTaxYear};
use module_sdk_ledger::prelude::*;

use crate::domain::calendar::{self, DeclarationDeadlines};
use crate::domain::decl_period::DeclPeriod;
use crate::model::policy::payment_count;
use crate::model::status::{Group, Timeline};

/// Whether the declaration of `year` carries the increase: the payer is of group 2 or 3 on its last
/// day (п. 297-1.7 ПКУ names these two groups; group 4 has its own declaration).
fn carries(timeline: &Timeline, year: Year) -> bool {
    timeline
        .single_on(year.last_day())
        .map(OnDate::into_value)
        .is_some_and(|s| matches!(s.group, Some(Group::G2 | Group::G3)))
}

/// The amount that increases the single tax of the declaration for `year`: the positive difference
/// between the liability and the taxes paid (п. 297-1.7 ПКУ). `None` without a posted calculation.
pub fn increase(
    ctx: &dyn BoundedReads,
    org: &Id,
    timeline: &Timeline,
    year: Year,
) -> Result<Option<Amount>> {
    if !carries(timeline, year) {
        return Ok(None);
    }
    match ctx.port::<dyn MinimumTaxLiability>() {
        Some(port) => port.posted_increase(ctx, org, year),
        None => Ok(None),
    }
}

/// The whole liability of `year` for the annex of the declaration and for the notices; `None` when
/// the payer held no agricultural plot or its declaration carries no liability.
pub fn of_year(
    ctx: &dyn PostingReads,
    org: &Id,
    timeline: &Timeline,
    year: Year,
) -> Result<Option<MinimumTaxYear>> {
    if !carries(timeline, year) {
        return Ok(None);
    }
    match ctx.port::<dyn MinimumTaxLiability>() {
        Some(port) => port.year(ctx, org, year),
        None => Ok(None),
    }
}

/// [`of_year`] for the declaration of `period`: only that for the year carries the liability
/// (п. 297-1.1 ПКУ).
pub fn of_declaration(
    ctx: &dyn PostingReads,
    org: &Id,
    period: DeclPeriod,
    year: Year,
) -> Result<Option<MinimumTaxYear>> {
    if period != DeclPeriod::Year {
        return Ok(None);
    }
    of_year(ctx, org, &Timeline::load(ctx, org)?, year)
}

/// The deadlines of the declaration for `year` and of the payment of the increase: a part of the
/// single tax of that declaration (п. 297-1.8 ПКУ), it is paid with it. A payer that was in group 3
/// in the year files by the quarterly period, a payer of groups 1–2 by the annual one.
pub fn deadlines(
    ctx: &dyn BoundedReads,
    org: &Id,
    timeline: &Timeline,
    year: Year,
) -> Result<DeclarationDeadlines> {
    let cal = NormCalendar::load(ctx)?;
    let count = payment_count(ctx, org, year.last_day())?;
    if timeline.quarterly_year(year) {
        calendar::quarterly(&cal, year.last_day(), count)
    } else {
        calendar::annual(&cal, year, count)
    }
}
