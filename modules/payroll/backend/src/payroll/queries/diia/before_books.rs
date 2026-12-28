//! The income of the days of a period that precede the start of the books
//! ([`module_sdk_ledger::closing::accounting_start`]). The share of the qualified income is
//! required «за кожен календарний рік» (Закон № 1667-IX, п. 4 ч. 1 ст. 5), so a year whose books
//! started after 1 January needs the income of its earlier months too. The core document «Обороти
//! до початку обліку» holds it as one total from 1 January to the day before the start
//! ([`YearFrame::pre_start`]): it goes to a period that has all of those days, as in the line 2000
//! of the form 2, and cannot be divided for a period that has a part of them.

use chrono::NaiveDate;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::year_frame::{PreStartData, PreStartPart, YearFrame};

/// The days of a period before the start of the books and what is known of their income.
#[derive(Debug, Clone, PartialEq)]
pub struct BeforeBooks {
    /// The first day of the books.
    pub start: NaiveDate,
    /// The first and the last day of the period before it.
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub income: IncomeBefore,
}

/// What is known of the income of the days before the books ([`BeforeBooks`]).
#[derive(Debug, Clone, PartialEq)]
pub enum IncomeBefore {
    /// The turnovers entered cover exactly these days.
    Entered(PreStartData),
    /// Nothing is entered, and the document can be: the period has all the days it covers.
    NotEntered,
    /// The turnovers entered are one total of other days too, so the income of these days is a part
    /// of it that nobody named.
    PartOf { from: NaiveDate, to: NaiveDate },
    /// Nothing is entered, and the document would not cover these days.
    Unknown,
}

/// The days of `from..=to` before the start of the books. `None` if the books cover the period, or
/// if the organization became a resident of Дія Сіті so late that no month under the requirement
/// (they start with the month after the status) precedes the books and no income is entered.
pub fn before_books(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Option<BeforeBooks>> {
    let start = module_sdk_ledger::closing::accounting_start(ctx, org)?;
    let Some(start) = start.filter(|s| *s > from) else {
        return Ok(None);
    };

    let income = income_before(ctx, org, start, (from, to))?;
    let entered = matches!(income, IncomeBefore::Entered(_));
    if !entered && resident_since_the_books(ctx, org, start, to)? {
        return Ok(None);
    }

    Ok(Some(BeforeBooks {
        start,
        from,
        to: dates::prev_day(start).min(to),
        income,
    }))
}

fn income_before(
    ctx: &ReadCtx<'_>,
    org: &Id,
    start: NaiveDate,
    (from, to): (NaiveDate, NaiveDate),
) -> Result<IncomeBefore> {
    let frame = YearFrame::of_date(ctx, org, start)?;
    // The books start on 1 January: the document of the turnovers does not exist for this year.
    let Some((first, last)) = frame.pre_start_range() else {
        return Ok(IncomeBefore::Unknown);
    };
    let data = frame.pre_start(ctx)?;
    let entered = data.has(&PreStartPart::Turnovers);
    let whole = from == first && to >= last;

    Ok(match (whole, entered) {
        (true, true) => IncomeBefore::Entered(data),
        (true, false) => IncomeBefore::NotEntered,
        (false, true) if to >= first => IncomeBefore::PartOf {
            from: first,
            to: last,
        },
        (false, _) => IncomeBefore::Unknown,
    })
}

/// Whether the first month under the requirements of ст. 5 (the one after the month the status was
/// acquired) is not before the books.
fn resident_since_the_books(
    ctx: &ReadCtx<'_>,
    org: &Id,
    start: NaiveDate,
    to: NaiveDate,
) -> Result<bool> {
    let status = ctx.tax_regime(org, to)?.diia_city;
    Ok(status.is_some_and(|s| Period::of(s.since).next().first_day() >= start))
}
