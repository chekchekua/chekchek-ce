//! The part of the step `fop.income_check` about the month of the state registration of an
//! entrepreneur of groups 1–2 closed before the program knew that it is on the general system
//! ([`REGISTRATION_MONTH`]). The program does not change the closed month: it names the income, the
//! taxes and what to do.

use module_sdk_ledger::format;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start;

use crate::model::changed_rules::REGISTRATION_MONTH;
use crate::model::status::Timeline;
use crate::queries::{general, income};
use crate::rules::notices::FopNotice;

/// The years in which the tax of a past year can still be charged (п. 102.1 ПКУ).
const LIMITATION: i32 = 3;

/// The warning of the first month that the program books by the rule.
pub(super) fn notice(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    period: Period,
) -> Result<Option<Notice>> {
    let Some(kept) = rule_start::fixed_through(ctx, org, &REGISTRATION_MONTH)? else {
        return Ok(None);
    };
    if Period::of(dates::next_day(kept)) != period {
        return Ok(None);
    }
    let registered = timeline
        .records
        .iter()
        .filter_map(|s| {
            let month = Period::of(s.registration_date?);
            s.fixed_group_registration_month(month).then_some(month)
        })
        .find(|month| month.first_day() <= kept && period.year() - month.year() <= LIMITATION);
    let Some(month) = registered else {
        return Ok(None);
    };

    // The program taxes the rest of the month itself.
    let until = month.last_day().min(kept);
    let mut sum = Amount::ZERO;
    for m in income::income_rows(ctx, org, month.first_day(), until)? {
        let r = income::record(&m)?;
        if r.rate_class.is_some() {
            sum += income::signed(&r);
        }
    }
    if !sum.is_positive() {
        return Ok(None);
    }
    let tax = general::tax_of(ctx, sum, month.last_day())?;
    Ok(Some(
        Notice::new(
            FopNotice::RegistrationMonthBeforeUpdate,
            format!(
                "Дохід місяця державної реєстрації ({}) {} грн — дохід загальної системи, а ПДФО і військовий збір з нього не нараховано",
                month.label_ua(),
                format::amount(sum)
            ),
        )
        .cause(format!(
            "Ці дні закрито, задекларовано чи заборонено змінювати до оновлення програми, тож вона їх не змінила. Якщо витрат у ці дні не було, ПДФО {} грн і військовий збір {} грн",
            format::amount(tax.pdfo),
            format::amount(tax.military_levy)
        )),
    ))
}
