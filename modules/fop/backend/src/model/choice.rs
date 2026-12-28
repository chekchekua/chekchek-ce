//! Choice predicate `@kvedOfStatus` of the FOP module: the kinds of activity
//! (КВЕД) of the tax status in force on the date. Income from another kind of activity is
//! legal but taxed at 15 % (п. 293.4 ПКУ), so the condition is soft.

use std::collections::HashSet;

use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::prelude::*;

use crate::model::status::Timeline;
use module_sdk_ledger::core_catalogs::KVED;

/// `@kvedOfStatus ← date`.
pub const KVED_OF_STATUS: ChoicePredicate = ChoicePredicate {
    code: "kvedOfStatus",
    target: KVED,
    label: "КВЕД податкового статусу",
    eval: kveds_of_status,
    holds: kved_of_status,
};

/// The КВЕДи listed in the status of `org` on `date` (none when no status is in force).
pub fn kveds_on(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    date: Date,
) -> Result<HashSet<Id>> {
    Ok(Timeline::load(ctx, org)?
        .on(date)
        .map(OnDate::into_value)
        .map(|s| s.kveds.iter().map(|(k, _)| k.id()).collect())
        // saturate: an organisation without the timeline of its status has none
        .unwrap_or_default())
}

/// The date in the argument (the form's date as the client sends it), or `on` if it is blank or not
/// yet a date.
fn status_date(arg: &Value, on: Option<Date>) -> Option<Date> {
    arg.as_str()
        // saturate: a choice with no date (or a malformed one) is judged on the given date
        .and_then(|s| module_sdk_ledger::kernel::parse_date(s).ok())
        .or(on)
}

/// [`KVED_OF_STATUS`] for one КВЕД: looks in the organization's status on the date (its timeline is
/// read by the organization's key, a bounded read).
fn kved_of_status(
    ctx: &dyn module_sdk_ledger::InteractiveReads,
    q: &module_sdk_ledger::ChoiceHolds<'_>,
) -> Result<bool> {
    let module_sdk_ledger::ChoiceHolds { org, arg, on, id } = *q;
    match status_date(arg, on) {
        Some(d) => Ok(kveds_on(ctx, org, d)?.contains(id)),
        None => Ok(false),
    }
}

fn kveds_of_status(
    ctx: &ReadCtx<'_>,
    org: &Id,
    arg: &Value,
    on: Option<Date>,
) -> Result<HashSet<Id>> {
    match status_date(arg, on) {
        Some(d) => kveds_on(ctx, org, d),
        None => Ok(HashSet::new()),
    }
}

/// Registers the predicate.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<module_sdk_ledger::app::ChoicePredicates>(KVED_OF_STATUS);
}
