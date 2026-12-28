//! The history of the cost address of an operating lease taken: the core mechanism
//! [`module_sdk_ledger::analytics::address_history`] over «Рахунок витрат на оренду» of the
//! contract. A change of the address applies from the first month whose rent is not recognized yet.

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::analytics::address_history::{self, AddressChange, AddressHistory};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use crate::closing::lease_straight_line::LEASE_STEP;
use crate::extensions::contract::ContractTerms;
use crate::model::contract::{self, FinContract};
use crate::model::fin_kind::FinKind;

/// The history of the address of a contract being saved. An unreadable contract keeps the stored
/// one: the checks of the card report what is wrong with it.
pub fn track(ctx: &dyn PostingReads, item: &CatalogItem) -> Result<AddressHistory> {
    let Some(stored) = ctx.catalog_item_opt(&item.id)? else {
        return Ok(AddressHistory::default());
    };
    let (Ok(Some(old)), Ok(new)) = (
        contract::of_item(ctx, &stored),
        item.data.read(ContractTerms::F.expense),
    ) else {
        return AddressHistory::parse(&stored.data);
    };

    let change = AddressChange {
        old: old.terms.expense.clone(),
        new,
    };
    address_history::track(&stored.data, change, || last_recognized(ctx, &old))
}

/// The warning for a contract whose last change of the address does not apply to a recognized
/// month: the closed months keep the address their rent was recognized by.
pub fn change_note(ctx: &dyn BoundedReads, item: &CatalogItem) -> Result<Option<String>> {
    let Ok(Some(c)) = contract::of_item(ctx, item) else {
        return Ok(None);
    };
    if c.expense_history == AddressHistory::default() {
        return Ok(None);
    }

    let last = last_recognized(ctx, &c)?;
    Ok(c.expense_history.change_note(last, "оренду"))
}

/// The last month whose rent the closing recognized under this contract, by the entries of the step
/// on the settlement account of the contract.
fn last_recognized(ctx: &dyn BoundedReads, c: &FinContract) -> Result<Option<Period>> {
    if c.kind != FinKind::LeaseInOperating {
        return Ok(None);
    }

    let account = c.account();
    let subs = c.subs(&ctx.chart()?, &account);
    let [counterparty, contract, ..] = subs.as_slice() else {
        return Ok(None);
    };
    let key = SubcontoKey::new(&account, counterparty).sub2(contract);
    let entries = ctx.key_entries(&c.org, &key, None, None)?;
    Ok(entries
        .iter()
        .filter(|e| e.source.as_str() == LEASE_STEP)
        .map(|e| Period::of(e.moment.date))
        .max())
}
