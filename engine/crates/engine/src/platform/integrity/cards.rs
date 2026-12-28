//! The balances of the objects kept by cards against the accounts: the part of «Звірка регістрів з
//! рахунками» for the accounts without a ledger mirror ([`super::mirror`]), such as the non-current
//! assets, whose cost and depreciation are kept in the ledger under the card. A module that keeps
//! such objects contributes the comparison to the point [`CardReconciliations`]: an amount typed on
//! the account without a card, or under a card that the module does not account for, is a
//! difference. Unlike a difference of a mirror it is not a defect of the program, so the source
//! `engine.reconciliation` of «Перевірка обліку» does not take these rows.

use kernel::{Amount, Date, Id};
use serde_json::{Map, Value};

use crate::error::Result;
use crate::platform::app::{Many, Point};
use crate::posting::PostingReads;

/// One key of the comparison: an object (or the balance without a card) and one of its amounts.
#[derive(Debug, Clone, PartialEq)]
pub struct CardRow {
    /// The group of objects: its code (`assets.fixed_assets`) and its name.
    pub register: &'static str,
    pub register_label: &'static str,
    /// The amount compared (`cost`) and its name.
    pub resource: &'static str,
    pub resource_label: &'static str,
    /// The accounts the balance is on.
    pub accounts: Vec<String>,
    /// The object as the user reads it.
    pub key: String,
    /// Its identity (`{"asset": id}`).
    pub key_values: Map<String, Value>,
    /// What the module accounts for by the card.
    pub card_value: Amount,
    /// The balance of the accounts.
    pub ledger_value: Amount,
}

/// The comparison of a module's cards with their accounts at the end of a day.
pub struct CardReconciliation {
    pub rows: fn(&dyn PostingReads, &Id, Date) -> Result<Vec<CardRow>>,
}

/// The extension point (`Many`) for the comparisons of cards with accounts.
pub struct CardReconciliations;

// surface: the point CardReconciliations: the balances of the objects kept by cards against the
// accounts, in the report «Звірка регістрів з рахунками» (`Many`)
impl Point for CardReconciliations {
    type Item = CardReconciliation;
    type Arity = Many;
    const NAME: &'static str = "card_reconciliations";
}
