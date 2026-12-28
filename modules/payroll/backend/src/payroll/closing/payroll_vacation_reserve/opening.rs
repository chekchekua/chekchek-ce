//! The opening balance of 471: the days of the vacations unused on the start of the accounting are
//! a liability of the past periods (НП(С)БО 11 п. 13, 17), so the previous accounting holds their
//! provision on 471 and the accountant brings it as an opening balance. Without that balance the
//! inventory of 31.12 charges those days to the expenses of the year. The step says so in the first
//! month of the accounting, while the balance is still easy to enter, and in the first December.

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use super::before_start::before_start_diagnostic;
use super::need::{Need, need_on};
use super::parts::ReserveSum;
use super::{N, RESERVE_ACCOUNT};
use crate::model::policy::PayrollPolicy;
use crate::payroll::calc::Env;

/// Compares the unused days on the start of the accounting with the opening balance of 471, both
/// ways: the days nobody confirmed ([`before_start_diagnostic`]) and the days without a balance.
/// It changes no entry.
///
/// Nothing is said when the policy kept no reserve in the first month: the need of the past is then
/// provided by the month the reserve is introduced in ([`super::initial_provision`]).
pub(super) fn check_opening(
    ctx: &ReadCtx<'_>,
    env: &Env<'_>,
    org: &Id,
    period: Period,
    out: &mut StepOutcome,
) -> Result<()> {
    let Some(start) = module_sdk_ledger::closing::accounting_start(ctx, org)? else {
        return Ok(());
    };
    let first = Period::of(start);
    let first_december = period.is_year_end() && period.year() == first.year();
    if period != first && !first_december {
        return Ok(());
    }
    let policy = PayrollPolicy::for_org(ctx, org, first.last_day())?;
    let Some(eve) = start.pred_opt().filter(|_| policy.vacation_reserve) else {
        return Ok(());
    };

    let need = need_on(ctx, env, org, &policy, eve, None)?;
    // The inventory of a first December names the same days itself, at the average of that day.
    if period == first && !period.is_year_end() {
        before_start_diagnostic(&need.before_start, out);
    }
    let opening = ctx.account_net(
        org,
        &AccountQuery::new(RESERVE_ACCOUNT),
        MomentBound::end_of_day(eve),
    )?;
    if opening.is_zero() && need.total.is_positive() {
        out.diagnostics
            .push(Notice::new(N::VacationReserveNoOpeningBalance, text(&need, eve)).into());
    }
    Ok(())
}

/// The days of the past periods have no provision: how much of it is missing, by its two parts (the
/// opening balance of 471 is entered by them).
fn text(need: &Need, eve: chrono::NaiveDate) -> String {
    let mut sum = ReserveSum::default();
    for part in need.by_key.values() {
        sum += *part;
    }
    let money = module_sdk_ledger::kernel::format_amount_ua;
    let estimate = if need.estimated.is_empty() {
        ""
    } else {
        ". Це оцінка: заробіток частини розрахункового періоду не введено"
    };
    format!(
        "На {} є невикористані дні відпусток, а залишку рахунку 471 немає. За цими днями забезпечення мало б бути {} грн: оплата відпусток {} грн і ЄСВ {} грн{estimate}. Без залишку інвентаризація на 31 грудня віднесе цю суму минулих періодів на витрати року",
        module_sdk_ledger::kernel::format_date_ua(eve),
        money(sum.total()),
        money(sum.pay),
        money(sum.esv),
    )
}
