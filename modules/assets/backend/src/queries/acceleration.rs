//! The accelerated tax depreciation of an asset (п. 43-1 підрозд. 4 розд. XX ПКУ): the term it was
//! put into use with ([`acceleration_of`]) and what the breach of its conditions returns to the
//! result ([`breach_of`]). «Якщо … до закінчення строку … об'єкт … використовується не у власній
//! господарській діяльності або продається», the period of the breach takes back the whole
//! depreciation by п. 43-1 and gives the depreciation of the same months by п. 138.3, so the ledger
//! holds the first and the second is replayed month by month over the same balances.

use module_sdk_ledger::prelude::*;

use crate::domain::accelerated::{Acceleration, Breach};
use crate::domain::accrual::{Balances, monthly_amounts, months_used, tax_opening_gap_of};
use crate::model::AssetCard;
use crate::model::catalogs::fixed_asset::accelerated::accelerated_term;
use crate::model::policy::AssetsPolicy;
use crate::queries::book::AssetBook;
use crate::queries::pending::Pending;
use crate::queries::plan_bases::plan_bases;
use crate::queries::state;

/// The acceleration of a card put into use on `commissioned_on`.
pub fn acceleration_of(
    ctx: &dyn BoundedReads,
    card: &AssetCard,
    commissioned_on: Date,
) -> Result<Option<Acceleration>> {
    if !card.accelerated {
        return Ok(None);
    }
    Ok(
        accelerated_term(ctx, card, commissioned_on)?.map(|term| Acceleration {
            term,
            broken_in: card.acceleration_broken_in(),
        }),
    )
}

/// The card with the tax depreciation in force on `date`: the term and the method of п. 43-1 until
/// the month of a breach inclusive, those of the card without the mark otherwise. What the form of
/// a commissioning shows; the plans take [`acceleration_of`].
pub fn with_tax_terms_on(
    ctx: &dyn BoundedReads,
    card: AssetCard,
    commissioned_on: Date,
    date: Date,
) -> Result<AssetCard> {
    let acceleration = acceleration_of(ctx, &card, commissioned_on)?;
    Ok(taxed(card, acceleration, Period::of(date)))
}

/// [`with_tax_terms_on`] for an asset with a history: after an improvement made when the term of
/// п. 43-1 was over, the card is depreciated by п. 138.3 again. What the state of a card and its
/// form show.
pub fn with_tax_terms_in_use(
    ctx: &dyn BoundedReads,
    org: &Id,
    card: AssetCard,
    commissioned_on: Date,
    date: Date,
) -> Result<AssetCard> {
    if !card.accelerated {
        return Ok(card);
    }
    let book = AssetBook::of(ctx, org, &card)?;
    let (period, at) = (Period::of(date), MomentBound::end_of_day(date));
    let none = Pending::NONE;
    let bases = plan_bases(ctx, &book, &card, commissioned_on, period, at, &none)?;
    Ok(taxed(card, bases.acceleration, period))
}

fn taxed(card: AssetCard, acceleration: Option<Acceleration>, period: Period) -> AssetCard {
    match acceleration.filter(|a| a.applies(period)) {
        Some(a) => a.of(card),
        None => AssetCard {
            accelerated: false,
            ..card
        },
    }
}

/// What leaves the conditions of п. 43-1: the asset with its book, the month of the breach and the moment its
/// ledger is read at.
#[derive(Clone, Copy)]
pub struct BreachAt<'a> {
    pub book: &'a AssetBook,
    pub card: &'a AssetCard,
    pub commissioned_on: Date,
    pub period: Period,
    pub at: MomentBound,
}

/// The breach of the conditions of п. 43-1 in the month `b.period`; `None` when the asset is not
/// depreciated by them, has breached them before, or has served the whole term. `accelerated` is
/// the accumulated tax depreciation through the last depreciated month `through`.
pub fn breach_of(
    ctx: &dyn BoundedReads,
    b: BreachAt<'_>,
    (through, accelerated): (Period, Amount),
) -> Result<Option<Breach>> {
    let Some(acceleration) = acceleration_of(ctx, b.card, b.commissioned_on)? else {
        return Ok(None);
    };
    if !acceleration.applies(b.period) {
        return Ok(None);
    }
    // The paused months are not months of use (НП(С)БО 7 п. 4): the term is longer by them.
    let paused = b.book.paused_months(b.period, b.at)?;
    let served = months_used(b.commissioned_on, b.period.prev())
        .saturating_sub(state::paused_before(&paused, b.period));
    if served >= acceleration.term.get() {
        return Ok(None);
    }

    let breach = Breach {
        accelerated,
        regular: regular_through(ctx, b, through)?,
    };
    Ok(Some(breach).filter(|b| !b.is_nothing()))
}

/// The tax depreciation of the asset by п. 138.3 from its commissioning through `through`: the plan
/// of the card without the acceleration, month after month over the costs of the ledger, each month
/// after the ones replayed before it.
fn regular_through(ctx: &dyn BoundedReads, b: BreachAt<'_>, through: Period) -> Result<Amount> {
    let regular = AssetCard {
        accelerated: false,
        accelerated_ended_on: None,
        ..b.card.clone()
    };
    let mut replay = Replay {
        ctx,
        b,
        card: &regular,
        // The months replayed differ from the ledger by these amounts.
        shift: Pending::NONE,
        opening: None,
        accumulated: Amount::ZERO,
    };
    let mut period = Period::of(b.commissioned_on);
    while period <= through {
        replay.month(period)?;
        period = period.next();
    }
    Ok(replay.accumulated)
}

struct Replay<'a> {
    ctx: &'a dyn BoundedReads,
    b: BreachAt<'a>,
    card: &'a AssetCard,
    shift: Pending,
    /// The depreciation by п. 138.3 of the months the opening balances contain, once passed.
    opening: Option<Amount>,
    accumulated: Amount,
}

impl Replay<'_> {
    fn month(&mut self, period: Period) -> Result<()> {
        let (ctx, book, card) = (self.ctx, self.b.book, self.card);
        let end = if period == self.b.period {
            self.b.at
        } else {
            MomentBound::end_of_day(period.last_day())
        };
        let start = MomentBound::start_of_day(period.first_day());
        let ledger = book.balances(end);
        let started = book.balances(start).tax_accumulated;
        let mut before = Balances {
            tax_accumulated: started,
            ..ledger
        };
        before.tax_accumulated = self.shift.added_to(before, period).tax_accumulated;

        let basis = AssetsPolicy::for_org(ctx, &book.org, period.last_day())?.year_basis;
        let on = self.b.commissioned_on;
        let mut bases = plan_bases(ctx, book, card, on, period, end, &self.shift)?;
        if let Some((covered, entered)) = bases.tax_opening {
            // The opening balances entered the depreciation by п. 43-1 of the months they contain.
            let regular = match self.opening {
                Some(regular) => regular,
                None => entered + tax_opening_gap_of(card, on, period, &before, basis, &bases),
            };
            self.opening = Some(regular);
            bases.tax_opening = Some((covered, regular));
            if months_used(on, period) <= covered {
                self.replayed(period, (started, ledger.tax_accumulated), regular);
                return Ok(());
            }
        }
        let output = book.output(end)?;
        let (_, _, tax) = monthly_amounts(card, on, period, &before, output, basis, &bases);
        self.replayed(
            period,
            (started, ledger.tax_accumulated),
            before.tax_accumulated + tax,
        );
        Ok(())
    }

    /// Records that the depreciation by п. 138.3 through `period` is `regular`, while the ledger
    /// moved from `started` to `ended` in the month.
    fn replayed(&mut self, period: Period, (started, ended): (Amount, Amount), regular: Amount) {
        let shifted = self.shift.total().1 + started;
        self.shift.add(
            period,
            Amount::ZERO,
            (regular - shifted) - (ended - started),
        );
        self.accumulated = regular;
    }
}
