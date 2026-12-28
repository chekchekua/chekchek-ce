//! What a payment of ЄСВ за себе pays: the quarter whose contribution is still owed. The calendar
//! (`super::obligations`) and the purpose of the tax payment (the port
//! [`module_sdk_ledger::ports::OwnTaxDebt`]) read the opening debt by the same rule.

use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::closing::accounting_start;
use module_sdk_ledger::kernel::{OnDate, Year, dates};
use module_sdk_ledger::ports::TaxDebtPeriod;
use module_sdk_ledger::prelude::*;

use crate::domain::calendar;
use crate::domain::esv::exempt_on;
use crate::model::rates::EsvRates;
use crate::model::status::Timeline;
use crate::model::taxes::FopTax;
use crate::queries::esv::{esv_month, opening_month};
use crate::queries::opening::{self, default_esv_from, esv_months_before};

/// The ЄСВ за себе for the months of the quarter of `date` up to `date` (the day of the opening
/// balances, the day before the start of the books): the part of the opening debt of ЄСВ that
/// belongs to that quarter, which is due after it (ч. 8 ст. 9 Закону № 2464-VI). The contributions
/// are those of the opening data; without it, the least the months can owe, the minimum
/// contribution of each.
pub(crate) fn opening_of_quarter(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    timeline: &Timeline,
    date: Date,
) -> Result<Amount> {
    let start = dates::next_day(date);
    let quarter = Period::of(date).quarter_start();
    let mut sum = Amount::ZERO;

    if let Some(o) = opening::of_year(ctx, org, Year::of(start))? {
        for month in o
            .esv
            .iter()
            .filter(|m| m.period >= quarter && m.period.last_day() <= date)
        {
            sum += opening_month(ctx, month)?.esv;
        }
        return Ok(sum);
    }

    let Some(status) = timeline.on(start).map(OnDate::into_value) else {
        return Ok(sum);
    };
    for month in esv_months_before(default_esv_from(timeline, start), start) {
        if month < quarter {
            continue;
        }
        let rates = EsvRates::load(ctx, month)?;
        if exempt_on(status, month.last_day(), &rates, false).is_none() {
            sum += rates.of(rates.min_base());
        }
    }
    Ok(sum)
}

/// The quarter `payment` of ЄСВ за себе is for, and its deadline: the last quarter that
/// ended before the date while its contribution or an older debt is owed, otherwise the quarter of
/// the date, paid ahead. `payment` itself is not counted. `None` if the start of the books is not
/// known.
pub(crate) fn paid_quarter(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    payment: &Document,
) -> Result<Option<TaxDebtPeriod>> {
    let (org, date) = (&payment.org, payment.date);
    let (Some(start), Some(tax)) = (accounting_start(ctx, org)?, FopTax::EsvSelf.find(ctx)?) else {
        return Ok(None);
    };
    let timeline = Timeline::load(ctx, org)?;
    let this = Period::of(date).quarter_start();
    let ended = this.prev();
    // The balance before the quarter that ended, or the opening one, and what was accrued after it.
    let from = Period::of(start).max(ended.quarter_start());
    let before = dates::prev_day(from.first_day().max(start));
    let account = module_sdk_ledger::core_catalogs::tax_account(&tax)?;
    let id = tax.id.to_string();
    let key = SubcontoKey::new(&account, &id);
    let mut owed = -ctx.account_net_of(org, &key, MomentBound::end_of_day(before))?;
    if before >= this.first_day() {
        owed -= opening_of_quarter(ctx, org, &timeline, before)?;
    }

    let mut month = from;
    while month <= ended {
        if let Some(m) = esv_month(ctx, org, &timeline, month)? {
            owed += m.esv;
        }
        month = month.next();
    }
    let chart = ctx.chart()?;
    for e in ctx.key_entries(org, &key, Some(dates::next_day(before)), Some(date))? {
        let paid = chart.is_under(&e.entry.dr, &account)
            && e.entry.dr_sub[0].as_deref() == Some(id.as_str());
        if paid && e.recorder_id != payment.id {
            owed -= e.entry.amount;
        }
    }

    let quarter_end = if owed.is_positive() {
        ended
    } else {
        this.next().next()
    };
    Ok(Some(TaxDebtPeriod {
        quarter_end,
        due: calendar::esv_quarter(&NormCalendar::load(ctx)?, quarter_end)?,
    }))
}
