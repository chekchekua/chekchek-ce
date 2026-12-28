//! The changes of the carrying amount of an asset that are not depreciation, improvement or
//! disposal: a revaluation (НП(С)БО 7 п. 16–20) and an impairment loss or its reversal (п. 31, 32),
//! by month, and the month from which the depreciation counts from the new amount.
//!
//! The module has no document for them: the accountant enters them by a manual operation. A
//! revaluation brings the carrying amount to the fair value «на дату балансу» (п. 16), and that
//! amount holds the depreciation of the month that ends on this date (п. 29 абз. 1: monthly). So the
//! month of the entry is depreciated from the former amount and the next one from the new amount,
//! as after a change of the estimates (п. 25 абз. 2, п. 28).
//!
//! Before [`CHANGED_VALUE_FROM_NEXT_MONTH`] a revaluation counted as made at the start of its month
//! and an impairment loss started no plan. The months closed by that rule keep it.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::fixed_through;

use super::book::AssetBook;
use crate::domain::estimates::{ChangeKind, Remark, ValueChange};
use crate::model::changed_rules::CHANGED_VALUE_FROM_NEXT_MONTH;

impl ChangeKind {
    /// The kind of an entry on an asset by its other account (Наказ № 291).
    pub(super) fn of(account: &str) -> Option<ChangeKind> {
        const KINDS: [(&str, ChangeKind); 5] = [
            (acc::REVALUATION_CAPITAL.code(), ChangeKind::Revaluation),
            (
                acc::NONCURRENT_ASSET_MARKDOWN.code(),
                ChangeKind::Revaluation,
            ),
            (acc::OTHER_INCOME_ITEMS.code(), ChangeKind::Revaluation),
            (acc::IMPAIRMENT_LOSSES.code(), ChangeKind::Impairment),
            (
                acc::IMPAIRMENT_REVERSAL_INCOME.code(),
                ChangeKind::Impairment,
            ),
        ];
        KINDS
            .iter()
            .find(|(code, _)| account.starts_with(code))
            .map(|(_, kind)| *kind)
    }
}

/// The changes of an asset through a moment.
pub(super) struct ValueChanges {
    changes: Vec<(Date, ChangeKind, ValueChange)>,
    /// The last day of the former rule ([`CHANGED_VALUE_FROM_NEXT_MONTH`]).
    former_through: Option<Date>,
}

impl ValueChanges {
    /// The changes made through `at`. A document with an entry on the asset against an account of a
    /// change ([`ChangeKind::of`]) makes one: all its entries on the asset count, so the Dt 131 Ct
    /// 10x leg of a уцінка is included too.
    pub(super) fn of(
        ctx: &dyn BoundedReads,
        book: &AssetBook,
        at: MomentBound,
    ) -> Result<ValueChanges> {
        let sides = Sides(book);
        // An entry between the cost and the depreciation is on both accounts.
        let entries: BTreeMap<i64, &StoredGlEntry> = [&book.cost, &book.depreciation]
            .into_iter()
            .flat_map(|account| account.through(at))
            .map(|e| (e.id, e))
            .collect();

        let mut documents: BTreeMap<Id, ChangeKind> = BTreeMap::new();
        for e in entries.values() {
            if let Some(kind) = sides.corresponding(e).and_then(ChangeKind::of) {
                let known = documents.entry(e.recorder_id).or_insert(kind);
                *known = (*known).min(kind);
            }
        }

        let mut changes: BTreeMap<Id, (Date, ChangeKind, ValueChange)> = BTreeMap::new();
        for e in entries.values() {
            let Some(kind) = documents.get(&e.recorder_id) else {
                continue;
            };
            let change = changes.entry(e.recorder_id).or_insert((
                e.moment.date,
                *kind,
                ValueChange::default(),
            ));
            sides.add(e, &mut change.2);
        }

        let former_through = if changes.is_empty() {
            None
        } else {
            fixed_through(ctx, &book.org, &CHANGED_VALUE_FROM_NEXT_MONTH)?
        };
        Ok(ValueChanges {
            changes: changes.into_values().collect(),
            former_through,
        })
    }

    /// Whether the change made in `month` acts from the next month.
    fn acts_from_next(&self, month: Period) -> bool {
        self.former_through
            .is_none_or(|last| month.last_day() > last)
    }

    /// The first months of the plans that count from a changed amount, for an asset whose first
    /// month of use is `first`.
    pub(super) fn bases(&self, first: Period) -> BTreeSet<Period> {
        self.changes
            .iter()
            .filter_map(|(date, kind, _)| {
                let month = Period::of(*date);
                if self.acts_from_next(month) {
                    // A change in the month of the commissioning acts from the first month of use.
                    return Some(month.next()).filter(|p| *p >= first);
                }
                match kind {
                    ChangeKind::Revaluation => Some(month),
                    ChangeKind::Impairment => self.first_open_month(),
                }
                .filter(|p| *p > first)
            })
            .collect()
    }

    /// The first month of the new rule in a database of an earlier release.
    fn first_open_month(&self) -> Option<Period> {
        let month = Period::of(self.former_through?);
        Some(if self.acts_from_next(month) {
            month
        } else {
            month.next()
        })
    }

    /// The first impairment of the months closed by the former rule, when `period` is the first month
    /// of the new one.
    fn impaired_before_update(&self, period: Period) -> Option<Date> {
        if self.first_open_month() != Some(period) {
            return None;
        }
        self.changes
            .iter()
            .filter(|(date, kind, _)| *kind == ChangeKind::Impairment && Period::of(*date) < period)
            .map(|(date, _, _)| *date)
            .min()
    }

    /// The changes of `month` that its own depreciation does not count.
    pub(super) fn not_yet_acting(&self, month: Period) -> ValueChange {
        if self.acts_from_next(month) {
            self.sum(month, |_| true)
        } else {
            ValueChange::default()
        }
    }

    /// The revaluations of `month` that count as made at its start, by the former rule.
    pub(super) fn made_at_start_of(&self, month: Period) -> ValueChange {
        if self.acts_from_next(month) {
            ValueChange::default()
        } else {
            self.sum(month, |kind| kind == ChangeKind::Revaluation)
        }
    }

    fn sum(&self, month: Period, wanted: impl Fn(ChangeKind) -> bool) -> ValueChange {
        let mut out = ValueChange::default();
        for (date, kind, change) in &self.changes {
            if Period::of(*date) == month && wanted(*kind) {
                out.cost += change.cost;
                out.accumulated += change.accumulated;
            }
        }
        out
    }

    /// The first change of `month` not made on its last day, though it brings the amount to a
    /// balance sheet date. The months of the former rule give none.
    fn within(&self, month: Period) -> Option<(Date, ChangeKind)> {
        self.changes
            .iter()
            .filter(|(date, _, _)| Period::of(*date) == month && *date != month.last_day())
            .map(|(date, kind, _)| (*date, *kind))
            .min()
            .filter(|_| self.acts_from_next(month))
    }

    /// The remarks for the closing of `period`.
    pub(super) fn remarks(&self, period: Period) -> [Option<Remark>; 2] {
        [
            self.within(period)
                .map(|(date, kind)| Remark::WithinMonth(date, kind)),
            self.impaired_before_update(period)
                .map(Remark::ImpairedBeforeUpdate),
        ]
    }
}

/// The sides of the entries on the asset.
struct Sides<'a>(&'a AssetBook);

impl Sides<'_> {
    /// The other account of an entry on the asset.
    fn corresponding<'e>(&self, e: &'e StoredGlEntry) -> Option<&'e str> {
        let Sides(book) = self;
        if book.cost.debited(e) || book.depreciation.debited(e) {
            Some(&e.entry.cr)
        } else if book.cost.credited(e) || book.depreciation.credited(e) {
            Some(&e.entry.dr)
        } else {
            None
        }
    }

    fn add(&self, e: &StoredGlEntry, change: &mut ValueChange) {
        let Sides(book) = self;
        change.cost += book.cost.signed(e);
        change.accumulated -= book.depreciation.signed(e);
    }
}
