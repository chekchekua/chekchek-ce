//! The depreciation of the months before a document that are not closed yet.
//!
//! The depreciation of a month is accrued by its closing. A disposal may be posted before the
//! months before it are closed, so the ledger does not hold their depreciation yet, and their
//! closings will accrue it later (the asset is still in use in them). The document therefore
//! accrues only its own month, but the accumulated depreciation it writes off, the residual value
//! and the minimum VAT base (п. 188.1 ПКУ) must already hold those months (П(С)БО 7 п. 29, 33).
//! [`Pending`] is what the closings will accrue: it runs the same plan
//! ([`crate::domain::accrual::monthly_amounts`]) month after month over the months the closing plan
//! will close ([`module_sdk_ledger::closing::months_to_close_before`]).

use std::collections::BTreeMap;

use module_sdk_ledger::closing::months_to_close_before;
use module_sdk_ledger::prelude::*;

use crate::domain::accrual::{Balances, monthly_amounts};
use crate::model::policy::AssetsPolicy;
use crate::model::{AssetCard, groups};
use crate::queries::acceleration::{BreachAt, breach_of};
use crate::queries::book::AssetBook;
use crate::queries::plan_bases::plan_bases;
use crate::queries::state;

/// The depreciation of an asset that the closings of the months not closed yet will accrue, by
/// month: (accounting, tax).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pending(BTreeMap<Period, (Amount, Amount)>);

impl Pending {
    /// Nothing is pending: the ledger holds every month before the one asked about.
    pub const NONE: Pending = Pending(BTreeMap::new());

    /// What the months before `period` that are not closed will accrue for `card`.
    pub fn before(
        ctx: &dyn BoundedReads,
        org: &Id,
        card: &AssetCard,
        period: Period,
    ) -> Result<Pending> {
        Ok(Pending::with_book(ctx, org, card, period)?.0)
    }

    /// [`Pending::before`] with the book of the asset, when it was read for some months.
    fn with_book(
        ctx: &dyn BoundedReads,
        org: &Id,
        card: &AssetCard,
        period: Period,
    ) -> Result<(Pending, Option<AssetBook>)> {
        let mut out = Pending::NONE;
        // As the closing step: a one-off asset has no monthly part, and natural resources (114) are
        // not depreciated.
        if card.fully_one_off() || groups::not_depreciated(card.account.code()) {
            return Ok((out, None));
        }
        let months = months_to_close_before(ctx, org, period)?;
        if months.is_empty() {
            return Ok((out, None));
        }
        let book = AssetBook::of(ctx, org, card)?;
        for month in months {
            let (accounting, tax) = out.month(ctx, &book, card, month)?;
            out.add(month, accounting, tax);
        }
        Ok((out, Some(book)))
    }

    /// The depreciation the closing of `month` will accrue, after the pending months before it.
    fn month(
        &self,
        ctx: &dyn BoundedReads,
        book: &AssetBook,
        card: &AssetCard,
        month: Period,
    ) -> Result<(Amount, Amount)> {
        let at = MomentBound::end_of_day(month.last_day());
        let usage = book.usage(at)?;
        let (true, Some(commissioned_on)) = (usage.in_use, usage.commissioned_on) else {
            return Ok((Amount::ZERO, Amount::ZERO));
        };
        let balances = self.added_to(book.balances(at), month);
        let output = book.output(at)?;
        let basis = AssetsPolicy::for_org(ctx, &book.org, month.last_day())?.year_basis;
        let bases = plan_bases(ctx, book, card, commissioned_on, month, at, self)?;
        let (_, accounting, tax) = monthly_amounts(
            card,
            commissioned_on,
            month,
            &balances,
            output,
            basis,
            &bases,
        );
        // A breach of the conditions of п. 43-1 by the card is recorded by the closing of its month.
        let mut tax_change = tax;
        if card.acceleration_broken_in() == Some(month) {
            let b = BreachAt {
                book,
                card,
                commissioned_on,
                period: month,
                at,
            };
            if let Some(breach) = breach_of(ctx, b, (month, balances.tax_accumulated + tax))? {
                tax_change += breach.change();
            }
        }
        Ok((accounting, tax_change))
    }

    /// Adds the depreciation of `month` (accounting, tax).
    pub fn add(&mut self, month: Period, accounting: Amount, tax: Amount) {
        if accounting.is_zero() && tax.is_zero() {
            return;
        }
        let sums = self.0.entry(month).or_default();
        sums.0 += accounting;
        sums.1 += tax;
    }

    /// The whole pending depreciation (accounting, tax).
    pub fn total(&self) -> (Amount, Amount) {
        self.0
            .values()
            .fold((Amount::ZERO, Amount::ZERO), |(a, t), (accounting, tax)| {
                (a + *accounting, t + *tax)
            })
    }

    /// The balances of the ledger with the pending depreciation of the months before `period`.
    pub fn added_to(&self, balances: Balances, period: Period) -> Balances {
        let mut out = balances;
        for (accounting, tax) in self.0.range(..period).map(|(_, amounts)| amounts) {
            out.accumulated += *accounting;
            out.tax_accumulated += *tax;
        }
        out
    }
}

/// The balances of an asset at a moment of `period`, with the depreciation that the months before
/// it not closed yet will accrue.
pub fn balances_due(
    ctx: &dyn BoundedReads,
    org: &Id,
    card: &AssetCard,
    (period, at): (Period, MomentBound),
) -> Result<(Balances, Pending)> {
    let (pending, book) = Pending::with_book(ctx, org, card, period)?;
    let ledger = match book {
        Some(book) => book.balances(at),
        None => state::balances(ctx, org, card, at)?,
    };
    let balances = pending.added_to(ledger, period);
    Ok((balances, pending))
}
