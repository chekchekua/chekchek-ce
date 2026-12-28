//! The port of the inventory counts: what an enterprise counts before its annual financial
//! statements and which counts it has drawn up (Закон № 996-XIV ст. 10 ч. 1; Положення про
//! інвентаризацію активів та зобов'язань, наказ Мінфіну від 02.09.2014 № 879, розд. I п. 7, 10,
//! https://zakon.rada.gov.ua/laws/show/z1365-14).
//!
//! The module that keeps an object names it and its counts: the non-current assets, the goods of a
//! warehouse or of a shop, the work in progress, the money, the settlements. The arity is `Many`:
//! the closing module gathers the contributions, compares the counts with the objects before the
//! year is closed and lists them in the protocol of the commission. A provider says nothing about
//! the terms: from which day a count serves the annual statements is the norm the closing reads.

use kernel::{Amount, Date, Id};

use crate::error::Result;
use crate::kinds::Warehouse;
use crate::posting::PostingReads;
use crate::typed::Ref;

/// A kind of objects with a term of the count of its own (розд. I п. 10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CountSubject {
    /// Fixed assets, other non-current tangible and intangible assets.
    NonCurrentAssets,
    /// Land, buildings and other real estate: once in three years.
    RealEstate,
    /// Inventories, except the work in progress.
    Inventories,
    /// The work in progress.
    WorkInProgress,
    /// The cash desks.
    Cash,
    /// The money on the bank accounts.
    BankMoney,
    /// The receivables and payables of the counterparties.
    Settlements,
}

/// What one count covers: a warehouse, an asset, a cash desk. The provider makes the key of an
/// object and of its counts the same way.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct CountKey(String);

impl CountKey {
    /// The object `id` of `kind` («warehouse», «cash_desk»).
    pub fn of(kind: &str, id: impl std::fmt::Display) -> Self {
        CountKey(format!("{kind}:{id}"))
    }
}

/// An object on the books that must be counted.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CountObject {
    pub subject: CountSubject,
    pub key: CountKey,
    /// The catalog item that names the object to the accountant; `None` when it has none.
    pub item: Option<Id>,
}

/// A count drawn up by the commission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CountRecord {
    /// The document of the count.
    pub document: Id,
    pub date: Date,
    /// What it counted.
    pub covers: Vec<CountObject>,
    /// The shortage found, in hryvnias (not negative); `None` when the count does not state it: it
    /// has no rows yet, or its currency has no rate.
    pub shortage: Option<Amount>,
    /// The surplus found, in hryvnias (not negative), `None` as for the shortage.
    pub surplus: Option<Amount>,
    /// What else it found, in words for the protocol of the commission: the debts not confirmed, the
    /// debts past the limitation period.
    pub findings: Option<String>,
}

impl CountRecord {
    /// A count that found neither a shortage nor a surplus.
    pub fn without_difference(document: Id, date: Date, covers: Vec<CountObject>) -> Self {
        CountRecord {
            document,
            date,
            covers,
            shortage: Some(Amount::ZERO),
            surplus: Some(Amount::ZERO),
            findings: None,
        }
    }
}

impl CountObject {
    /// The work in progress of an organization as one object: the module that keeps 23 counts it by
    /// its own rows, so every provider names it with the same key.
    pub fn work_in_progress() -> Self {
        CountObject {
            subject: CountSubject::WorkInProgress,
            key: CountKey::of("account", crate::acc::PRODUCTION.code()),
            item: None,
        }
    }

    /// The inventories of a warehouse or of a shop: whichever module counts it, the key is the same.
    pub fn warehouse(warehouse: Ref<Warehouse>) -> Self {
        CountObject {
            subject: CountSubject::Inventories,
            key: CountKey::of("warehouse", warehouse.id()),
            item: Some(warehouse.id()),
        }
    }
}

/// A module's objects of the counts and their counts.
#[engine_macros::scoped]
pub trait InventoryCounts: Send + Sync {
    /// The objects of `org` with a balance at the end of `at`.
    fn objects(&self, ctx: &dyn PostingReads, org: &Id, at: Date) -> Result<Vec<CountObject>>;

    /// The counts of `org` dated within `from..=to`.
    fn counts(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        from: Date,
        to: Date,
    ) -> Result<Vec<CountRecord>>;
}
