//! The profit tax of a year whose books started after 1 January. The tax is computed from the
//! beginning of the year (ПКУ п. 137.4), and the months before the start are known only from the
//! document «Обороти до початку обліку» ([`YearFrame::pre_start`]).
//!
//! The step «Нарахування податку на прибуток» and line 18 of the return take the tax those months
//! accrued from one function, [`tax_before_books`]. What the document cannot give (the tax
//! differences, the advance on the dividends, the operations of the special conditions) is named
//! by a notice, because the line it is missing from still has a sum.

use module_sdk_ledger::closing::gl::{acc, net_or_zero};
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kernel::format_date_ua;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::forms::Dec0;
use module_sdk_ledger::year_frame::{PreStartData, PreStartPart, PreStartTaxDifference, YearFrame};

use super::profit_tax::ProfitTaxComputation;
use crate::domain::format::money;
use crate::queries::capital_tax::{period_text, regime_period_of};
use crate::queries::profit_tax_regime::IncomeSource;
use crate::regforms::j0100130::previous_same_regime;
use crate::rules::notices::{ClosingFormNotice, ClosingNotice};

/// The line of form № 4 with the dividends («Виплати власникам»).
const DIVIDENDS_LINE: &str = "4200";

/// The days of the year before the start of the books, with what is entered about them.
struct BeforeBooks {
    first: Date,
    last: Date,
    start: Date,
    data: PreStartData,
}

impl BeforeBooks {
    /// `None` if the books cover the year or start after `to`.
    fn of(ctx: &ReadCtx<'_>, org: &Id, to: Date) -> Result<Option<Self>> {
        let frame = YearFrame::of_date(ctx, org, to)?;
        let Some((first, last)) = frame.pre_start_range() else {
            return Ok(None);
        };
        let start = frame.books_from();
        if to < start {
            return Ok(None);
        }
        let data = frame.pre_start(ctx)?;
        Ok(Some(BeforeBooks {
            first,
            last,
            start,
            data,
        }))
    }

    /// The enterprise worked before the start: its turnovers are entered.
    fn worked(&self) -> bool {
        self.data.has(&PreStartPart::Turnovers)
    }

    /// The debit less the credit of 98.
    fn tax(&self) -> Amount {
        let (dr, cr) = self.data.turnover(acc::PROFIT_TAX_EXPENSE);
        dr - cr
    }

    /// The financial result before the tax: income (7) less expenses (9 without 98). Class 8, the
    /// costs by element, is in the expenses already.
    fn result_before_tax(&self) -> Amount {
        self.data
            .turnovers
            .iter()
            .filter(|t| {
                !t.account.starts_with('8') && !t.account.starts_with(acc::PROFIT_TAX_EXPENSE)
            })
            .map(|t| t.cr - t.dr)
            .sum()
    }

    fn days(&self) -> String {
        period_text(self.first, self.last)
    }
}

/// The profit tax accrued before the start of the books: the turnover of 98 of the document
/// «Обороти до початку обліку», which the income statement of the year includes (the provider of
/// `IncomeStatementTotals` takes the data «до початку обліку» for a period from 1 January). The
/// previous program accrued the tax of those months, so it is tax «нараховано раніше», not tax to
/// accrue again. Zero for a period that the data do not belong to.
pub(crate) fn tax_before_books(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Amount> {
    Ok(match BeforeBooks::of(ctx, org, to)? {
        Some(b) if b.first == from => b.tax(),
        Some(_) | None => Amount::ZERO,
    })
}

/// The figures of the appendices РІ and АМ entered for the months before the start of the books.
/// None for a period that the data do not belong to.
pub(crate) fn tax_differences(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Vec<PreStartTaxDifference>> {
    Ok(match BeforeBooks::of(ctx, org, to)? {
        Some(b) if b.first == from => b.data.tax_differences,
        Some(_) | None => Vec::new(),
    })
}

/// Line 18 of the return for the year to `to` when the previous reporting period of the year,
/// `previous`, ended before the start of the books: line 17 of a return the program did not make.
/// It is the tax the closing takes as «нараховано раніше» ([`tax_before_books`]), not a new
/// computation: that return may have had differences the program does not know. `None` if the
/// program has the previous period.
pub(crate) fn line_18_before_books(
    ctx: &ReadCtx<'_>,
    org: &Id,
    previous: Period,
    from: Date,
    to: Date,
) -> Result<Option<Dec0>> {
    let frame = YearFrame::of_date(ctx, org, to)?;
    if previous.last_day() >= frame.books_from() {
        return Ok(None);
    }
    let tax = tax_before_books(ctx, org, from, to)?;
    Ok(Some(Dec0::round_uah(tax.decimal())))
}

/// The notice of a return or a closing whose year has no turnovers before the start of the books.
/// `label` is the period of the return. `None` if the books cover the period or the turnovers are
/// entered.
pub(crate) fn turnovers_missing(
    ctx: &ReadCtx<'_>,
    org: &Id,
    to: Date,
    label: &str,
) -> Result<Option<Notice>> {
    let Some(b) = BeforeBooks::of(ctx, org, to)?.filter(|b| !b.worked()) else {
        return Ok(None);
    };
    Ok(Some(Notice::new(
        ClosingFormNotice::PreStartMissing,
        format!(
            "Облік у програмі ведеться з {start}: декларація за {label} складається з початку року, а доходів і витрат з {from} до {before} програма не має — вона показує лише {start}–{end}. Якщо підприємство працювало до {start}, внесіть їх документом «Обороти до початку обліку» (розділ «Головне»)",
            start = format_date_ua(b.start),
            end = format_date_ua(to),
            from = format_date_ua(b.first),
            before = format_date_ua(b.last),
        ),
    )))
}

/// The notice that the income of the previous year is not entered, though the enterprise worked in
/// it: retained earnings are in the opening balances. The reporting period and the duty to apply the
/// differences follow from that income (ПКУ пп. 134.1.1, п. 137.4, 137.5).
fn prior_income_unknown(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    c: &ProfitTaxComputation,
) -> Result<Option<Notice>> {
    let Some(limit) = c
        .regime
        .limit
        .filter(|_| c.regime.income_source == IncomeSource::None)
    else {
        return Ok(None);
    };
    let frame = YearFrame::of_date(ctx, org, period.last_day())?;
    let opened = MomentBound::end_of_day(dates::prev_day(frame.books_from()));
    if net_or_zero(ctx, org, acc::RETAINED, opened)?.is_zero() {
        return Ok(None);
    }

    let year = period.year();
    let (reporting, differences) = match (c.regime.yearly(), c.tax_differences) {
        (true, true) => ("рік", "застосовуються"),
        (true, false) => ("рік", "не застосовуються"),
        (false, true) => ("квартал", "застосовуються"),
        (false, false) => ("квартал", "не застосовуються"),
    };
    Ok(Some(Notice::new(
        ClosingNotice::ProfitTaxPriorIncomeUnknown,
        format!(
            "Дохід {prior} року не введено: податок пораховано за обліковою політикою (звітний період — {reporting}, податкові різниці {differences}). Якщо дохід {prior} року перевищив {limit}, звітний період — квартал, а різниці обов'язкові. Введіть його у вікні «Податок на прибуток: режим {year}»",
            prior = year - 1,
            limit = money(limit),
        ),
    )))
}

/// The notices about the tax of the general conditions, for the closing step, the return and its
/// package: the tax before the start is not entered, the differences before it are not known.
pub(crate) fn tax_notices(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    c: &ProfitTaxComputation,
) -> Result<Vec<Notice>> {
    let to = period.last_day();
    let mut out: Vec<Notice> = prior_income_unknown(ctx, org, period, c)?
        .into_iter()
        .collect();
    let Some(b) = BeforeBooks::of(ctx, org, to)?.filter(BeforeBooks::worked) else {
        return Ok(out);
    };
    // An annual payer has no previous return in the year.
    let previous = match c.regime.yearly() {
        true => None,
        false => previous_same_regime(ctx, org, period)?.filter(|p| p.last_day() < b.start),
    };
    if previous.is_some()
        && c.part.from == b.first
        && b.tax().is_zero()
        && b.result_before_tax().is_positive()
    {
        out.push(Notice::new(
            ClosingFormNotice::PreStartProfitTaxMissing,
            format!(
                "Податок на прибуток, нарахований за період {}, не внесено: рядок 18 декларації дорівнює нулю, а рядок 19 і проводка закриття — податок за весь час з початку року. Додайте в документ «Обороти до початку обліку» рахунок 981, оборот Дт — рядок 17 останньої декларації, поданої до початку обліку",
                b.days()
            ),
        ));
    }
    if c.tax_differences && c.part.from <= b.last && !b.data.has(&PreStartPart::TaxDifferences) {
        out.push(Notice::new(
            ClosingFormNotice::PreStartDifferencesMissing,
            format!(
                "Доходи й витрати взято з початку року, а податкові різниці — лише з {}: амортизації, забезпечень, резервів та інших різниць за період {} програма не має, тож рядок 03 РІ і податок неповні. Внесіть їх на вкладці «Податкові різниці» документа «Обороти до початку обліку» (розділ «Головне»); якщо різниць не було — рядок із сумою 0",
                format_date_ua(b.start),
                b.days()
            ),
        ));
    }
    Ok(out)
}

/// The notice of the return about the dividends declared before the start of the books: the program
/// does not know the advance paid on them (ПКУ пп. 57.1-1.2), so the lines 16 and 20–22 are
/// without it.
pub(crate) fn dividends_notice(ctx: &ReadCtx<'_>, org: &Id, to: Date) -> Result<Option<Notice>> {
    let Some(b) = BeforeBooks::of(ctx, org, to)? else {
        return Ok(None);
    };
    let dividends: Amount = b
        .data
        .equity
        .iter()
        .filter(|e| e.line == DIVIDENDS_LINE)
        .map(|e| -e.amount)
        .sum();
    if !dividends.is_positive() {
        return Ok(None);
    }
    Ok(Some(Notice::new(
        ClosingFormNotice::PreStartDividendsMissing,
        format!(
            "За період {} нараховано дивіденди {}: авансового внеску, сплаченого з них до початку обліку, програма не має, тож у рядках 16, 20–22 і додатках АВ та ЗП його немає. Якщо внесок сплачено, додайте його до цих рядків за даними попередньої програми (пп. 57.1-1.2 ПКУ)",
            b.days(),
            money(dividends)
        ),
    )))
}

/// The notice of the return on the special conditions of Дія Сіті: the operations equated to the
/// withdrawal of capital before the start of the books are not in the program.
pub(crate) fn withdrawals_notice(ctx: &ReadCtx<'_>, org: &Id, to: Date) -> Result<Option<Notice>> {
    let Some(b) = BeforeBooks::of(ctx, org, to)?.filter(BeforeBooks::worked) else {
        return Ok(None);
    };
    let from = regime_period_of(ctx, org, to)?.from.max(b.first);
    if from > b.last {
        return Ok(None);
    }
    Ok(Some(Notice::new(
        ClosingFormNotice::PreStartWithdrawalsMissing,
        format!(
            "Операцій з виведення капіталу за період {} програма не має: додаток ДІЯ і рядок 06.3 ДІЯ — лише з {}. Якщо до початку обліку були дивіденди чи інші такі операції, додайте їх до рядків додатка ДІЯ за даними попередньої програми",
            period_text(from, b.last),
            format_date_ua(b.start)
        ),
    )))
}

/// The notices of the return on the general conditions and of its package: `label` is the period of
/// the return.
pub(crate) fn return_notices(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    label: &str,
    c: &ProfitTaxComputation,
) -> Result<Vec<Notice>> {
    let to = period.last_day();
    let mut out: Vec<Notice> = turnovers_missing(ctx, org, to, label)?
        .into_iter()
        .collect();
    out.extend(tax_notices(ctx, org, period, c)?);
    out.extend(dividends_notice(ctx, org, to)?);
    Ok(out)
}
