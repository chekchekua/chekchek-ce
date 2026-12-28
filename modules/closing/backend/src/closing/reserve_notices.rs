//! The differences of ПКУ ст. 139 that the return takes by the letter of the law, although an expense
//! may then reduce the profit twice: the reserves formed in the years without the differences, and
//! the provision for the restoration of land plots of the opening balance. The closing of the year
//! names the amounts; the calculation is not changed. It also names the provision for the
//! restoration that entered the cost of an asset, because the norm on it is ambiguous.

use module_sdk_ledger::closing::gl::end_of;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_profile::profile_on;

use super::profit_tax::ProfitTaxComputation;
use super::reserve_differences::{land_restoration, reserves_on};
use crate::domain::format::money;
use crate::queries::profit_tax_regime::regime;
use crate::rules::notices::ClosingNotice;

/// The notices of the closing of a year with the differences (`period` is a December).
pub(super) fn year_notices(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    c: &ProfitTaxComputation,
) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    if !c.regime.apply_differences {
        return Ok(out);
    }
    out.extend(formed_without_differences(ctx, org, period, c)?);

    let to = period.last_day();
    let land = land_restoration(ctx, org, dates::first_day_of_year(to), to)?;
    if !land.in_asset_cost.is_zero() {
        out.push(Notice::new(
            ClosingNotice::LandRestorationInCost,
            format!(
                "Забезпечення відновлення земельних ділянок (478), включене у вартість об'єкта, {} збільшує фінансовий результат у рядку 2.1.1 додатка РІ (позиція податкової служби); норма неоднозначна",
                money(land.in_asset_cost)
            ),
        ));
    }
    if land.used_from_opening.is_positive() {
        out.push(Notice::new(
            ClosingNotice::LandRestorationUsed,
            format!(
                "Використання забезпечення 478 на {} покрито вступним залишком. Рядок 2.2.1 додатка РІ зменшує прибуток на цю суму. Якщо під час створення забезпечення прибуток не збільшували (рядок 2.1.1 декларації того року), сума зменшить прибуток двічі — амортизацією і цим рядком",
                money(land.used_from_opening)
            ),
        ));
    }
    Ok(out)
}

/// The first year with the differences after a year without them: what the reserves on 1 January
/// already took from the profit.
fn formed_without_differences(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    c: &ProfitTaxComputation,
) -> Result<Option<Notice>> {
    let last = period.year() - 1;
    let december = Period::new(last, 12).map_err(|e| Error::internal(e.to_string()))?;
    // Without a start (no date on the card, no opening balances) every year is in these books.
    let in_books = module_sdk_ledger::closing::accounting_start(ctx, org)?
        .is_none_or(|start| start <= december.last_day());
    if !in_books {
        // The books of the last year are elsewhere: whether it had the differences is not known.
        return Ok(None);
    }
    let general = profile_on(ctx, org, december.last_day())?
        .tax_system()
        .is_general();
    if general && regime(ctx, org, last)?.apply_differences {
        return Ok(None);
    }

    let kept = reserves_on(ctx, org, end_of(december))?;
    let balance = kept.provisions + kept.doubtful;
    if !balance.is_positive() {
        return Ok(None);
    }
    let within = |used: Amount, balance: Amount| used.max_of(Amount::ZERO).min_of(balance);
    // A debt written off to expenses both increases (РІ 2.1.3) and decreases (РІ 2.2.3) the result.
    let doubtful = c.reserves.doubtful_released + c.reserves.written_off_bad
        - c.reserves.written_off_over_reserve;
    let decrease =
        within(c.reserves.provisions_decrease(), kept.provisions) + within(doubtful, kept.doubtful);
    Ok(Some(Notice::new(
        ClosingNotice::ReservesOfYearsWithoutDifferences,
        format!(
            "{} — перший рік з податковими різницями, а на 01.01.{} є забезпечення (472–476, 478) і резерв сумнівних боргів (38) на {}, створені без різниць. Їх використання і зменшення за рік у межах цього залишку — {} — зменшило прибуток у додатку РІ, хоча створення його не збільшувало",
            period.year(),
            period.year(),
            money(balance),
            money(decrease)
        ),
    )))
}
