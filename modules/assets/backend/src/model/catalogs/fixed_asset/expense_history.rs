//! The history of the depreciation cost address that the card keeps (`expenseHistory`): the core
//! mechanism [`module_sdk_ledger::analytics::address_history`] over «Рахунок витрат на
//! амортизацію». A change of the address of an asset with depreciation accrued applies from the
//! first month not depreciated yet.

use module_sdk_ledger::analytics::address_history::{self, AddressChange, AddressHistory};
use module_sdk_ledger::prelude::*;

use super::AssetCard;
use crate::queries::plan_bases::last_accrual;

/// The history of the address of a card being saved (called by the `fill` of the extension
/// `crate::extensions::fixed_asset::DepreciationOfAsset`). An unreadable card keeps the stored one:
/// the checks of the card report what is wrong with it.
pub fn track(ctx: &dyn PostingReads, item: &CatalogItem) -> Result<AddressHistory> {
    let Some(stored) = ctx
        .catalog_item_opt(&item.id)?
        .filter(|s| s.catalog_type == item.catalog_type)
    else {
        return Ok(AddressHistory::default());
    };
    let (Some(org), Ok(old), Ok(new)) =
        (item.org, AssetCard::parse(&stored), AssetCard::parse(item))
    else {
        return AddressHistory::parse(&stored.data);
    };

    let change = AddressChange {
        old: Some(old.expense.clone()),
        new: Some(new.expense),
    };
    address_history::track(&stored.data, change, || {
        Ok(last_accrual(ctx, &org, &old)?.map(Period::of))
    })
}

/// The warning for a card whose last change of the address does not apply to a depreciated month:
/// the closed months keep the address they were depreciated by.
pub fn change_note(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    item: &CatalogItem,
) -> Result<Option<String>> {
    let (Some(org), Ok(card)) = (item.org, AssetCard::parse(item)) else {
        return Ok(None);
    };
    if card.expense_history == AddressHistory::default() {
        return Ok(None);
    }

    let last = last_accrual(ctx, &org, &card)?.map(Period::of);
    Ok(card.expense_history.change_note(last, "амортизацію"))
}
