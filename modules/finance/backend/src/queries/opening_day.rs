//! The start of the interest of a contract taken over in the middle of its term, one rule for a
//! loan, a deposit under a contract and a finance lease. The balances hold the interest up to
//! their day, a cost of the periods before the ledger of the organization began (П(С)БО 31 п. 4,
//! НП(С)БО 14 розд. II п. 1: the finance costs are costs of the period for which they accrued), so
//! the closing accrues the days after them.
//!
//! The day of the balances itself: the last day of a month belongs to the month that the previous
//! ledger closed; any other day is in the first month closed here, so the closing accrues what the
//! balances lack of it («Введення залишків» on 01.12 with the interest through 30.11).

use chrono::NaiveDate;
use module_sdk_ledger::core_docs::OpeningBalance;
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::dates::{next_day, prev_day};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::RegKey;
use module_sdk_ledger::rule_start::acts_on;
use module_sdk_ledger::typed::{DimValue, Kind};

use crate::documents::finance_opening::OPENING_DOC;
use crate::domain::interest::InterestMethod;
use crate::model::at::At;
use crate::model::changed_rules::INTEREST_AFTER_OPENING;
use crate::model::contract::FinContract;
use crate::registers::DebtRecord;

/// The days of a contract that are not of this ledger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Before {
    /// The last day whose interest the closing does not accrue.
    pub through: NaiveDate,
    /// The day of the balances: the accruals recorded through it are theirs.
    pub held: NaiveDate,
}

impl Before {
    /// Before the balances of `day`.
    fn balances(day: NaiveDate) -> Before {
        let closes_month = kernel::Period::of(day).last_day() == day;
        Before {
            through: if closes_month { day } else { prev_day(day) },
            held: day,
        }
    }

    /// Before the debt that was first recorded on `day` by another document.
    fn debt(day: NaiveDate) -> Before {
        let through = prev_day(day);
        Before {
            through,
            held: through,
        }
    }

    /// The part of it up to the end of day `d`.
    pub fn up_to(self, d: NaiveDate) -> Before {
        Before {
            through: self.through.min(d),
            held: self.held.min(d),
        }
    }
}

/// The days of `c` before its debt came into this ledger, if the month after them was open when the
/// rule came into effect; `None` for a contract that began in the ledger.
///
/// Daily interest has no days before the debt: there is no principal on them. The interest of a
/// finance lease comes from the rows of its schedule, so a liability recorded after the first
/// payment date is one taken over, whatever document recorded it.
pub fn before(ctx: &dyn BoundedReads, c: &FinContract, at: At) -> Result<Option<Before>> {
    // The contract is the first dimension of `finance.debt`: one key.
    let key = RegKey::of(c.r().dim_text());
    let movements = ctx.key_movements(DebtRecord::CODE, &c.org, &key, None, Some(at.bound))?;
    let Some(day) = movements.iter().map(|m| m.moment.date).min() else {
        return Ok(None);
    };

    let mut before = None;
    for m in movements.iter().filter(|m| m.moment.date == day) {
        let recorder = ctx.document(&m.recorder_id)?.doc_type;
        if recorder == OpeningBalance::CODE || recorder == OPENING_DOC {
            before = Some(Before::balances(day));
        }
    }
    if before.is_none() && c.terms.interest_method == InterestMethod::Periodic {
        let first = c.terms.payment_dates().first().copied();
        before = first.filter(|f| *f < day).map(|_| Before::debt(day));
    }

    let Some(found) = before else {
        return Ok(None);
    };
    let acts = acts_on(
        ctx,
        &c.org,
        &INTEREST_AFTER_OPENING,
        next_day(found.through),
    )?;
    Ok(acts.then_some(found))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        kernel::parse_date(s).unwrap()
    }

    #[test]
    fn the_last_day_of_a_month_is_of_the_previous_ledger_and_the_first_day_is_not() {
        let month_end = Before::balances(d("2026-11-30"));
        assert_eq!(month_end.through, d("2026-11-30"));
        assert_eq!(month_end.held, d("2026-11-30"));

        let first_day = Before::balances(d("2026-12-01"));
        assert_eq!(first_day.through, d("2026-11-30"));
        assert_eq!(first_day.held, d("2026-12-01"));
    }
}
