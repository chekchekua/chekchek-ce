//! The «Закриття» signal «Інвентаризація перед річною звітністю»: from the first day of the term
//! (1 October) until December is closed it counts the objects on the books that no count covers yet
//! (Положення про інвентаризацію № 879, розд. I п. 7, 10). It reads the same query as the check of
//! the year-end closing ([`crate::closing::annual_counts`]).

use chrono::Datelike;
use module_sdk_ledger::Severity;
use module_sdk_ledger::access::{Perm, ProcAction};
use module_sdk_ledger::closing::sections::MONTH_PROCESSOR;
use module_sdk_ledger::closing::{accounting_start, recorded_closed_months};
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::review::target;
use module_sdk_ledger::review::{ReviewCtx, SignalMeta, SignalScope, SignalSource, SignalValue};
use module_sdk_ledger::sections::Section;
use module_sdk_ledger::typed::Kind;

use crate::documents::CountProtocol;
use crate::model::norms::ANNUAL_COUNT_MONTHS;
use crate::queries::annual_count::{Uncounted, in_words, uncounted, window_start};

/// The code of «Інвентаризація перед річною звітністю».
pub const ANNUAL_COUNT: &str = "closing.annual_count";

/// Who sees it: as the signals of the months (`closing_view`).
const SUBJECTS: &[Perm] = &[Perm::processor(MONTH_PROCESSOR, ProcAction::View)];

/// The balance date whose counts are due on `today`: the end of this year once its term has begun,
/// otherwise the end of the previous year while its December is not closed.
fn balance_due(ctx: &ReadCtx<'_>, org: &Id, today: Date) -> Result<Option<Date>> {
    let year_end = dates::last_day_of_month(Period::of(today).year_end().first_day());
    let Some((months, _)) = ANNUAL_COUNT_MONTHS.version(ctx, year_end)? else {
        return Ok(None);
    };
    if today >= window_start(year_end, months)? {
        return Ok(Some(year_end));
    }

    let december = Period::of(today).year_start().prev();
    let previous = dates::last_day_of_month(december.first_day());
    let kept = match accounting_start(ctx, org)? {
        Some(start) => start <= previous,
        // Without a start the program knows no books of the previous year.
        None => false,
    };
    let closed = recorded_closed_months(ctx, org)?.contains(&december);
    Ok((kept && !closed).then_some(previous))
}

struct AnnualCountDue;

impl SignalSource for AnnualCountDue {
    fn meta(&self) -> SignalMeta {
        SignalMeta::new(
            ANNUAL_COUNT,
            "Інвентаризація перед річною звітністю",
            "Активи й зобов'язання, які перед річною звітністю ще не проінвентаризовано: запаси, \
             необоротні активи й розрахунки — від 1 жовтня, каса, кошти в банку й незавершене \
             виробництво — від 1 листопада, нерухомість — раз на три роки (Положення № 879, \
             розд. I п. 7, 10). Нагадування діє до закриття грудня",
            SUBJECTS,
        )
        .place(Section::Closing, 60)
        .today()
        .heavy()
    }

    fn count(&self, ctx: &ReviewCtx<'_>, scope: &SignalScope) -> Result<SignalValue> {
        let read = ctx.read();
        let missing: Vec<Uncounted> = match balance_due(&read, &scope.org, scope.today)? {
            Some(balance) => uncounted(&read, &scope.org, balance, scope.today)?,
            None => Vec::new(),
        };
        let count = missing.iter().map(|m| m.items.len()).sum::<usize>();
        let text = if missing.is_empty() {
            String::new()
        } else {
            format!("Не проведено інвентаризацію: {}", in_words(&read, &missing))
        };
        // The term ends with the year: before that the counts are the current work.
        let severity = if scope.today.month() < 10 {
            Severity::Warning
        } else {
            Severity::Info
        };
        Ok(SignalValue::new(
            u32::try_from(count).map_err(Error::internal)?,
            text,
            severity,
            target::journal(Some(CountProtocol::CODE)),
        ))
    }
}

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.signals(AnnualCountDue);
}
