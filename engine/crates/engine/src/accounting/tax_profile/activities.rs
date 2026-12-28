//! The kinds of economic activity of an organization on a date. The «Податковий статус» of a payer
//! of the single tax names them ([`StatusActivities`]) and so gives them a date: from it on they are
//! the activities of the organization, and its card shows today's, read-only. The list stored in
//! the card applies on a date no such status covers (an organization without one, the time before
//! the first one).
//!
//! A form or a file of a period takes the activities on the last day of the period, so a later
//! change does not touch it.

use kernel::{Date, Id};
use serde_json::{Map, Value};

use crate::accounting::catalogs::{ACTIVITIES, OrganizationData, activity_rows};
use crate::catalog::CatalogItem;
use crate::error::{FieldError, Result};
use crate::ports::StatusActivities;
use crate::posting::BoundedReads;
use crate::typed::{FieldSet, TypedRow};

/// Puts the activities named by the status in force on `date` into the card data (the table
/// `activities` and the main one, `kved`, `kvedName`). Returns whether a status names any: the data
/// stay unchanged when none does (the card applies).
pub fn with_activities_on(
    ctx: &dyn BoundedReads,
    org: &Id,
    date: Date,
    data: &mut Map<String, Value>,
) -> Result<bool> {
    let Some(statuses) = ctx.app().port::<dyn StatusActivities>() else {
        return Ok(false);
    };
    let rows = statuses.activities_on(ctx, org, date)?;
    let Some(main) = rows.iter().find(|r| r.main) else {
        return Ok(false);
    };
    let Some(class) = ctx.catalog_item_opt(&main.kved.id())? else {
        return Ok(false);
    };

    let f = <OrganizationData as FieldSet>::F;
    data.write(f.kved, class.code);
    data.write(f.kved_name, class.name);
    let rows = rows.iter().map(|r| {
        let mut row = Map::new();
        r.write(&mut row);
        Value::Object(row)
    });
    data.insert(ACTIVITIES.to_string(), Value::Array(rows.collect()));
    Ok(true)
}

/// The card of a stored organization with the activities of today's status; `None` if no status
/// names any (the card is where they are set).
pub(crate) fn shown_today(
    ctx: &dyn BoundedReads,
    stored: &CatalogItem,
) -> Result<Option<CatalogItem>> {
    let mut shown = stored.clone();
    // now: the card of an organization shows today's activities, as it shows today's tax status
    let today = ctx.app().today();
    let named = with_activities_on(ctx, &stored.id, today, &mut shown.data)?;
    Ok(named.then_some(shown))
}

/// The error of a save that changes the activities of an organization whose status names them. The
/// list the card showed and the stored one come back unchanged and are none.
pub(crate) fn changed(
    stored: &CatalogItem,
    shown: &CatalogItem,
    incoming: &CatalogItem,
) -> Result<Option<FieldError>> {
    let list = |item: &CatalogItem| {
        let mut rows: Vec<_> = activity_rows(&item.data)
            .iter()
            .map(|r| (r.kved, r.main == Some(true)))
            .collect();
        rows.sort_by_key(|(kved, _)| kved.map(|k| k.id().to_string()));
        rows
    };
    // A caller that does not name the activities changes none.
    if !incoming.data.contains_key(ACTIVITIES) {
        return Ok(None);
    }
    let given = list(incoming);
    if given == list(shown) || given == list(stored) {
        return Ok(None);
    }

    let by_status = "Види діяльності змінюються документом «Податковий статус»";
    let message = match main_code(shown)? {
        Some(main) => format!("{by_status}: на сьогодні основний — {main}"),
        None => by_status.to_string(),
    };
    Ok(Some(FieldError::new(format!("data.{ACTIVITIES}"), message)))
}

/// Why the activities on the card are read-only. A card that keeps another main activity says for
/// which dates it still applies.
pub(crate) fn read_only_hint(stored: &CatalogItem, shown: &CatalogItem) -> Result<String> {
    let hint = super::card::STATUS_HINT;
    let today = main_code(shown)?;
    let Some(own) = main_code(stored)?.filter(|own| Some(own) != today.as_ref()) else {
        return Ok(hint.to_string());
    };
    Ok(format!(
        "{hint}. Раніше в картці було {own}: цей код лишається у формах і файлах за періоди до першого статусу з видами діяльності"
    ))
}

/// The code of the main activity of a card.
fn main_code(item: &CatalogItem) -> Result<Option<String>> {
    item.data.opt_text_at(OrganizationData::F.kved)
}
