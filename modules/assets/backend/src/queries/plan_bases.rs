//! The reads of the ledger behind the depreciation plans of an asset (see
//! [`crate::domain::estimates`]): the last month depreciated, and the base points of the plans of a
//! month: a change of the estimates, an improvement, a revaluation or an impairment, each from the
//! month after it (П(С)БО 7 п. 14, 16–20, 24–26, 31, 32; НП(С)БО 6 п. 6–8).

use module_sdk_ledger::acc;
use module_sdk_ledger::prelude::*;

use crate::closing::depreciation::STEP_CODE;
use crate::domain::accrual::{Balances, months_used, opening_months};
use crate::domain::estimates::{
    Base, ChangeKind, Opening, PlanBases, TaxCorrection, YearStart, revision_bases,
};
use crate::model::AssetCard;
use crate::model::catalogs::fixed_asset::estimate_history::correction_of;
use crate::queries::acceleration::acceleration_of;
use crate::queries::book::{AssetBook, on_asset, signed, under};
use crate::queries::pending::Pending;
use crate::queries::special_conditions::special_side;
use crate::queries::state;
use crate::queries::value_changes::ValueChanges;
use crate::registers::{TaxOp, TaxRecord};

pub(crate) fn last_accrual(
    ctx: &dyn BoundedReads,
    org: &Id,
    card: &AssetCard,
) -> Result<Option<Date>> {
    let asset = card.id.to_string();
    let mut last: Option<Date> = None;
    let depreciation = card.class.depreciation_account.code();
    for e in on_asset(ctx, org, depreciation, card.id)? {
        if under(&e.entry.cr, depreciation)
            && e.entry.cr_sub[0].as_deref() == Some(asset.as_str())
            && e.entry.amount.is_positive()
            && ChangeKind::of(&e.entry.dr).is_none()
        {
            last = last.max(Some(e.moment.date));
        }
    }
    let key = RegKey::of(card.id.id());
    for m in ctx.key_movements(TaxRecord::CODE, org, &key, None, None)? {
        let r = TaxRecord::of(&m)?;
        let accrued = match r.operation {
            TaxOp::Accrual | TaxOp::Opening => true,
            TaxOp::Commissioning
            | TaxOp::Disposal
            | TaxOp::HeldForSale
            | TaxOp::Improvement
            | TaxOp::AcquisitionTax
            | TaxOp::AccelerationBreach => false,
        };
        if m.sign > 0 && accrued && r.amount.is_positive() {
            last = last.max(Some(m.moment.date));
        }
    }
    Ok(last)
}

/// The first month whose depreciation is not accrued yet: a change of the estimates applies from
/// it. `None` if the asset has no accrued depreciation (the card can then be corrected freely) or
/// is not on the balance sheet.
pub fn first_unaccrued_period(
    ctx: &dyn BoundedReads,
    org: &Id,
    card: &AssetCard,
) -> Result<Option<(Period, Date)>> {
    let usage = state::usage(ctx, org, card.id, state::far_future())?;
    let Some(commissioned_on) = usage.commissioned_on.filter(|_| usage.in_use) else {
        return Ok(None);
    };
    let Some(last) = last_accrual(ctx, org, card)? else {
        return Ok(None);
    };
    let first = Period::of(commissioned_on).next();
    let from = Period::of(last).next();
    Ok(Some((
        if from < first { first } else { from },
        commissioned_on,
    )))
}

/// The operations that increase the initial cost of an asset in use: an improvement and the
/// compensating VAT liabilities of its purchase (п. 199.1 ПКУ, НП(С)БО 7 п. 8).
fn increases_cost(op: TaxOp) -> bool {
    matches!(op, TaxOp::Improvement | TaxOp::AcquisitionTax)
}

/// Dates of the increases of the initial cost of an asset ([`increases_cost`]).
fn improvements(book: &AssetBook, at: MomentBound) -> impl Iterator<Item = Date> {
    book.tax_through(at)
        .filter(|(_, r)| increases_cost(r.operation))
        .map(|(m, _)| m.moment.date)
}

/// Increase of the initial cost and of the tax cost by improvements and by the compensating VAT
/// liabilities within `period` through `at`: the debit of the asset account against its capital
/// investments account or 641 after commissioning, and the tax movements [`increases_cost`].
fn improvements_in(
    book: &AssetBook,
    card: &AssetCard,
    (period, commissioning): (Period, Option<Id>),
    at: MomentBound,
) -> (Amount, Amount) {
    let capital = card.class.capital_account.code();
    let accounting = book
        .cost
        .through(at)
        // Only debits of the asset account against its capital investments or the VAT of its
        // purchase count.
        .filter(|e| Period::of(e.moment.date) == period && book.cost.debited(e))
        .filter(|e| {
            // The commissioning itself is not an improvement: the production method depreciates its
            // month from the initial cost (НП(С)БО 7 п. 29 абз. 3).
            let purchase_vat = under(&e.entry.cr, acc::TAXES.code());
            (purchase_vat && commissioning.is_none())
                || (under(&e.entry.cr, capital) && Some(e.recorder_id) != commissioning)
        })
        .map(|e| e.entry.amount)
        .sum();
    let tax = book
        .tax_through(at)
        .filter(|(m, _)| Period::of(m.moment.date) == period)
        .filter(|(_, r)| {
            increases_cost(r.operation)
                && (commissioning.is_none() || r.operation != TaxOp::AcquisitionTax)
        })
        .map(|(m, r)| signed(m, r.cost))
        .sum();
    (accounting, tax)
}

/// The tax side of the opening balances (months, accumulated tax depreciation), the accounting
/// one and their date.
type Openings = (Option<(u32, Amount)>, Option<Opening>, Option<Date>);

/// The opening balances of an asset through `at` (the latest «Введення залишків»): for the tax
/// side, the months of depreciation they contain and the accumulated tax depreciation entered; for
/// the accounting side, the same months, the accumulated depreciation and output entered, and the
/// corrections made after them.
fn openings(book: &AssetBook, commissioned_on: Date, at: MomentBound) -> Result<Openings> {
    let Some((m, record)) = book.opening(at) else {
        return Ok((None, None, None));
    };
    let months = opening_months(commissioned_on, m.moment.date);
    let tax = (months, record.amount);
    let through = MomentBound::Through(m.moment);
    let accumulated = book.balances(through).accumulated;
    let output = book.output(through)?;
    Ok((
        Some(tax),
        Some(Opening {
            months,
            accumulated,
            output,
            corrections: corrections(book, m.moment, at),
        }),
        Some(m.moment.date),
    ))
}

/// The sum, credit − debit, of the entries on the accumulated depreciation of an asset after
/// `after` through `at`, except the depreciation of the closing step: these are the accountant's
/// corrections of past errors (НП(С)БО 6 п. 4).
fn corrections(book: &AssetBook, after: Moment, at: MomentBound) -> Amount {
    let depreciation = &book.depreciation;
    let net: Amount = depreciation
        .through(at)
        .filter(|e| e.moment > after && e.source != STEP_CODE)
        .map(|e| depreciation.signed(e))
        .sum();
    -net
}

/// Whether the reducing-balance methods count from the actual carrying amount on 1 January of the
/// year `january` begins (НП(С)БО 7 п. 26 пп. 2, 3): for an asset of the opening balances of
/// `opened_on` in a reporting year that began after them, and for a plan continued from a base point
/// of an earlier year ([`crate::domain::accrual::monthly_amounts`]).
fn counts_from_january(
    january: Period,
    opened_on: Option<Date>,
    bases: [Option<Period>; 2],
) -> bool {
    match opened_on {
        Some(date) => january.first_day() > date,
        None => bases.into_iter().flatten().any(|p| p < january),
    }
}

/// Base points of the plans for `period` of an asset commissioned on `commissioned_on`, as seen
/// at `at` (the end of the period, or the moment of a disposal within it), by the `book` of the asset. `pending` is the
/// depreciation of the months before `period` that the ledger does not hold yet.
pub fn plan_bases(
    ctx: &dyn BoundedReads,
    book: &AssetBook,
    card: &AssetCard,
    commissioned_on: Date,
    period: Period,
    at: MomentBound,
    pending: &Pending,
) -> Result<PlanBases> {
    let first = Period::of(commissioned_on).next();
    let improved: Vec<Period> = improvements(book, at)
        .map(|d| Period::of(d).next())
        .collect();
    let changes = ValueChanges::of(ctx, book, at)?;
    let changed = changes.not_yet_acting(period);
    let (tax_opening, mut opening, opened_on) = openings(book, commissioned_on, at)?;
    if let Some(o) = &mut opening {
        // The entries after the opening balances hold the changes of the month too.
        o.corrections -= changed.accumulated;
    }
    // A provisional decision: the tax side of an asset put into use on the special conditions of
    // Дія Сіті follows the accounting one through them, and starts again from its carrying amount
    // in the first month of the general conditions.
    let special = special_side(&book.special, commissioned_on, period);
    // The month after a breach of the conditions of п. 43-1 starts the plan of п. 138.3 from the
    // tax carrying amount the breach left.
    let acceleration =
        acceleration_of(ctx, card, commissioned_on)?.filter(|_| !special.follows_accounting);
    let broken = acceleration.and_then(|a| a.broken_in).map(Period::next);
    let latest = |tax: bool| -> Option<Period> {
        let return_months = special.returns.iter().copied().filter(|_| tax);
        revision_bases(card, tax)
            .into_iter()
            .chain(improved.iter().copied())
            .chain(return_months)
            .chain(broken.filter(|_| tax))
            .filter(|p| *p > first)
            .chain(changes.bases(first).into_iter().filter(|_| !tax))
            .filter(|p| *p <= period)
            .max()
    };
    // НП(С)БО 7 п. 29 абз. 4, п. 4: the paused months are not depreciated and are not months of use
    let paused = book.paused_months(period, at)?;
    let paused_before = |p: Period| state::paused_before(&paused, p);
    let used_before =
        |p: Period| months_used(commissioned_on, p.prev()).saturating_sub(paused_before(p));
    // In the month of the commissioning, its document sets the initial cost and improves nothing.
    let commissioning = if period == Period::of(commissioned_on) {
        book.usage(at)?.commissioned_by
    } else {
        None
    };
    let (acc_base, tax_base) = (latest(false), latest(true));
    let mut out = PlanBases {
        improvements: improvements_in(book, card, (period, commissioning), at),
        changed,
        remarks: changes.remarks(period),
        tax_opening,
        opening,
        tax_follows_accounting: special.follows_accounting,
        // The term of п. 43-1 runs from the commissioning, so a cost added after it has none: it is
        // depreciated by п. 138.3 over the rest of the useful life.
        acceleration: acceleration
            .filter(|a| tax_base.is_none_or(|p| used_before(p) < a.term.get())),
        paused: paused.contains(&period),
        paused_before: paused_before(period),
        ..PlanBases::default()
    };
    let january = period.year_start();
    if january >= first && counts_from_january(january, opened_on, [acc_base, tax_base]) {
        let start = MomentBound::start_of_day(january.first_day());
        let b = pending.added_to(book.balances(start), january);
        out.year_start = Some(YearStart {
            months_before: used_before(january),
            accumulated: b.accumulated,
            tax_accumulated: b.tax_accumulated,
        });
    }
    let measure = |p: Period| -> Result<(Balances, Qty, u32)> {
        let start = MomentBound::start_of_day(p.first_day());
        let b = pending.added_to(book.balances(start), p);
        let output = book.output(start)?;
        Ok((b, output, used_before(p)))
    };
    if let Some(p) = acc_base {
        let (b, output, months_before) = measure(p)?;
        // Only a month of the former rule has a revaluation made at its start.
        let revalued = changes.made_at_start_of(p);
        out.accounting = Some(Base {
            period: p,
            months_before,
            book_value: b.book_value() + revalued.cost - revalued.accumulated,
            accumulated: b.accumulated + revalued.accumulated,
            output,
        });
    }
    if let Some(p) = tax_base
        && correction_of(ctx, card, commissioned_on, p)?.is_some()
    {
        // Provisional: after a correction of the tax estimates of an old card, the plan's monthly
        // amount follows the lawful estimates from the month of the correction. Months closed
        // before it are not recalculated (as with the opening balances).
        let (b, output, months_before) = measure(p)?;
        out.tax_correction = Some(TaxCorrection {
            months: months_before,
            accumulated: b.tax_accumulated,
            output,
        });
    } else if let Some(p) = tax_base {
        let (b, output, months_before) = measure(p)?;
        out.tax = Some(Base {
            period: p,
            months_before,
            book_value: b.tax_book_value(),
            accumulated: b.tax_accumulated,
            // The tax production method takes the same output (ПКУ пп. 138.3.1 абз. 1).
            output,
        });
    }
    Ok(out)
}
