//! The monthly rate of groups 1–2 that was set in an earlier year. The council sets it in percent of
//! the subsistence minimum (group 1) or of the minimum wage (group 2) on 1 January of the tax year
//! (п. 293.2 ПКУ), and «Податковий статус» holds the amount in hryvnias, so a new year with another
//! minimum makes the amount doubtful, unless the status has the percent. The program does not change
//! it: the council may have decided anew. It names the amount by the usual percent, if the amount of the earlier year is one.

use module_sdk_ledger::closing::accounting_start;
use module_sdk_ledger::kernel::{OnDate, Percent, Rounding, Share, Year, format_amount_ua};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::model::rates::YearRates;
use crate::model::status::{FopStatus, Group, StatusReason, Timeline};
use crate::rules::notices::FopNotice;

/// The rate of a year that was set in an earlier one, when the minimum it is a share of was
/// another.
#[derive(Debug, Clone, PartialEq)]
pub struct EarlierRate {
    group: Group,
    rate: Amount,
    /// The year whose minimum the rate was entered by, and the minimum on its 1 January.
    set_in: Year,
    base_then: Amount,
    /// The year of the month, and the minimum on its 1 January.
    year: Year,
    base_now: Amount,
    /// The percent that the rate of the earlier year is exactly, and the amount by it now.
    by_percent: Option<(Percent, Amount)>,
}

impl EarlierRate {
    /// The rate in force in the month, if it was set in an earlier year by another minimum. A rate
    /// entered before the books began was right on their first day.
    pub fn of_month(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: &Id,
        timeline: &Timeline,
        month: Period,
    ) -> Result<Option<Self>> {
        let status = timeline.single_on(month.last_day()).map(OnDate::into_value);
        let Some((status, group)) = status.and_then(|s| Some((s, s.group?))) else {
            return Ok(None);
        };
        if !group.is_fixed() {
            return Ok(None);
        }
        // A percent follows the minimum of every year by itself.
        let Some(rate) = status.council_rate.only_amount() else {
            return Ok(None);
        };

        let year = month.year_of();
        let entered = match accounting_start(ctx, org)? {
            Some(start) => start.max(entered_on(timeline, status)),
            None => entered_on(timeline, status),
        };
        let set_in = Year::of(entered);
        if set_in >= year {
            return Ok(None);
        }

        let then = YearRates::load(ctx, set_in)?;
        let now = YearRates::load(ctx, year)?;
        let (base_then, base_now) = (then.monthly_base(group), now.monthly_base(group));
        if base_then == base_now {
            return Ok(None);
        }
        let by_percent = usual_percent(rate, base_then, then.max_monthly_rate(group))
            .map(|share| (share.as_percent(), base_now.part(share, Rounding::Kopeck)));
        Ok(Some(EarlierRate {
            group,
            rate,
            set_in,
            base_then,
            year,
            base_now,
            by_percent,
        }))
    }

    /// What is doubtful, with the amount by the percent of the earlier year.
    pub fn what(&self) -> String {
        let minimum = if self.group == Group::G1 {
            "прожитковий мінімум"
        } else {
            "мінімальна зарплата"
        };
        let year = self.year;
        let advice = match &self.by_percent {
            Some((percent, amount)) => format!(
                "Якщо рішення ради — {}, ставка з 01.01.{year} — {} грн на місяць",
                percent.format_ua(),
                format_amount_ua(*amount)
            ),
            None => format!("Звірте ставку з рішенням місцевої ради на {year} рік"),
        };
        format!(
            "Ставку єдиного податку {} грн на місяць введено за {} рік: {minimum} на 1 січня — {} грн, а на 01.01.{year} — {} грн. {advice} (п. 293.2 ПКУ)",
            format_amount_ua(self.rate),
            self.set_in,
            format_amount_ua(self.base_then),
            format_amount_ua(self.base_now),
        )
    }

    /// The same in the row of the calendar: the amount first, as the end of a long name is cut in a
    /// narrow window.
    pub fn hint(&self) -> String {
        match &self.by_percent {
            Some((percent, amount)) => {
                format!("за {} — {}", percent.format_ua(), format_amount_ua(*amount))
            }
            None => format!("ставка {} року", self.set_in),
        }
    }

    pub fn notice(&self) -> Notice {
        Notice::new(FopNotice::CouncilRateOfEarlierYear, self.what())
    }
}

/// The day the rate of `status` was entered. A status about something else (an exemption, the kinds
/// of activity) starts as a copy of the one before it, so the same amount for the same group stands
/// since the earlier one. «Зміна ставки» or another decision of the council enters the rate anew.
fn entered_on(timeline: &Timeline, status: &FopStatus) -> Date {
    let mut entered = status;
    for earlier in timeline.records.iter().rev() {
        if earlier.valid_from >= entered.valid_from {
            continue;
        }
        let copied = entered.reason != Some(StatusReason::RateChange)
            && earlier.group == entered.group
            && earlier.council_rate == entered.council_rate
            && earlier.council_decision == entered.council_decision;
        if !copied {
            break;
        }
        entered = earlier;
    }
    entered.valid_from
}

/// The percent of `base` that `rate` is exactly: a multiple of 0,5 % not over the limit `max`.
/// Another amount says nothing about the decision of the council.
fn usual_percent(rate: Amount, base: Amount, max: Amount) -> Option<Share> {
    (5..=1000_u64)
        .step_by(5)
        .map(|tenths| Share::percent(tenths, 1))
        .take_while(|share| base.part(*share, Rounding::Kopeck) <= max)
        .find(|share| base.part(*share, Rounding::Kopeck) == rate)
}

#[cfg(test)]
mod tests {
    use super::usual_percent;
    use module_sdk_ledger::prelude::Amount;

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    /// 3 328,00 × 9 % = 299,52; 8 647,00 × 20 % = 1 729,40; 8 647,00 × 17,5 % = 1 513,225 →
    /// 1 513,23.
    #[test]
    fn a_rate_that_is_a_usual_percent_names_it() {
        let of = |rate, base, max| {
            usual_percent(a(rate), a(base), a(max)).map(|s| s.as_percent().format_ua())
        };
        assert_eq!(of("299.52", "3328.00", "332.80").as_deref(), Some("9 %"));
        assert_eq!(of("1729.40", "8647.00", "1729.40").as_deref(), Some("20 %"));
        assert_eq!(
            of("1513.23", "8647.00", "1729.40").as_deref(),
            Some("17,5 %")
        );
        // A round sum of hryvnias is no usual percent.
        assert_eq!(of("300.00", "3328.00", "332.80"), None);
        assert_eq!(of("1500.00", "8647.00", "1729.40"), None);
    }
}
