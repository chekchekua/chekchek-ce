//! The tax differences of the reserve for doubtful debts (38) and of the provisions (47) in the
//! profit tax ([`super::ProfitTax`]): ПКУ ст. 139, РІ 2.1.1–2.2.3 of the return.

use module_sdk_ledger::acc;
use module_sdk_ledger::closing::gl::net_or_zero;
use module_sdk_ledger::gl::EntryQuery;
use module_sdk_ledger::prelude::*;
use serde::Serialize;

use crate::documents::bad_debt_writeoff::{WriteoffSource, written_off};
use crate::domain::profit_tax::{TaxBadDebt, WrittenOffAgainst, bad_debt_difference};
use crate::model::norms::DOUBTFUL_DEBT_DIFFERENCES;

/// Reserve for doubtful debts (Наказ 291).
const DOUBTFUL_RESERVE: &str = acc::DOUBTFUL_DEBTS_PROVISION.code();
/// Expense account of doubtful and bad debts.
const DOUBTFUL_EXPENSE: &str = acc::BAD_DEBTS.code();
/// Provisions (забезпечення).
const PROVISIONS: &str = acc::PROVISIONS.code();
/// Provisions for vacations (471) and for material incentives (477): payments related to the
/// remuneration of employees, which create no tax difference (пп. 139.1.1 ПКУ excludes them). The one
/// list for the differences of the year and for the deferred tax.
const PAYROLL_PROVISIONS: [&str; 2] = ["471", "477"];
/// The provision for the restoration of land plots (Інструкція № 291). Whether the part of it in the
/// cost of an asset gives a deferred tax is ambiguous (НП(С)БО 17 п. 7 «б», п. 9), so the deferred
/// tax leaves it out.
const LAND_RESTORATION: &str = acc::LAND_RESTORATION_PROVISION.code();

/// Expense accounts: production costs (23), expenses by elements (class 8) and by function (class
/// 9). When the corresponding account of a reserve or a provision is one of these, the amount is
/// its expense; any other account of class 2 is inventory (Дт 473 Кт 201: materials used for a
/// warranty repair at the expense of the provision).
fn is_expense(corr: &str) -> bool {
    corr.starts_with(acc::PRODUCTION.code()) || corr.starts_with('8') || corr.starts_with('9')
}

/// The cost of a non-current asset (10, 11, 15). A provision created with it (Дт 10, 15 Кт 478;
/// НП(С)БО 7 п. 8) is a provision formed: the depreciation of that cost reduces the profit, and so
/// does the use of the provision (пп. 139.1.2), so the creation increases it (пп. 139.1.1). The code
/// does not name this case, and the tax service reads it so (unverified).
fn is_asset_cost(corr: &str) -> bool {
    [
        acc::FIXED_ASSETS.code(),
        acc::OTHER_TANGIBLE_ASSETS.code(),
        acc::CAPITAL_INVESTMENTS.code(),
    ]
    .iter()
    .any(|account| corr.starts_with(account))
}

/// Receivable accounts a bad debt is written off from (34, 36, 37).
fn is_receivable(corr: &str) -> bool {
    corr.starts_with(acc::SHORT_TERM_BILLS_RECEIVED.code())
        || corr.starts_with(acc::CUSTOMERS.code())
        || corr.starts_with(acc::OTHER_DEBTORS_GROUP.code())
}

/// Income accounts (class 7): a reserve or a provision released to income.
fn is_income(corr: &str) -> bool {
    corr.starts_with('7')
}

/// Tax differences of reserves and provisions for the year to date (ПКУ ст. 139), from the
/// turnovers of 38 and 47 by corresponding account. Amounts keep the sign of storno entries:
/// a red storno of the formation reduces the formation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[schemars(rename = "ClosingReserveTaxDifferences")]
#[serde(rename_all = "camelCase")]
pub struct ReserveTaxDifferences {
    /// Expenses on forming provisions for future expenses, except the payroll provisions
    /// (Кт 472–478 against expenses or the cost of a non-current asset; пп. 139.1.1, РІ 2.1.1):
    /// increase the result.
    pub provisions_formed: Amount,
    /// Expenses covered from such provisions (Дт 472–478 against anything but expenses, the cost
    /// of non-current assets and income; пп. 139.1.2 абз. 2, РІ 2.2.1): decrease the result.
    pub provisions_used: Amount,
    /// Expenses on forming the reserve for doubtful debts (Кт 38 against expenses, Дт 944 Кт 38;
    /// пп. 139.2.1, РІ 2.1.2): increase the result.
    pub doubtful_formed: Amount,
    /// Release of the reserve for doubtful debts to income (Дт 38 Кт 719; пп. 139.2.2, РІ 2.2.2):
    /// decreases the result.
    pub doubtful_released: Amount,
    /// The decrease of provisions of 472–478 released to income (Дт 47 Кт 71x): «на суму
    /// коригування (зменшення) забезпечень … на яку збільшився фінансовий результат до
    /// оподаткування» (пп. 139.1.2 абз. 3 ПКУ, ред. Закону № 1797-VIII), РІ 2.2.1.1: decreases
    /// the result.
    pub provisions_released: Amount,
    /// Write-offs of receivables above the reserve (Дт 944 Кт 34–37), by the acts «Списання
    /// безнадійної дебіторської заборгованості» and by other documents (пп. 139.2.1 абз. 3, РІ
    /// 2.1.3; the edition by date is [`crate::model::norms::DOUBTFUL_DEBT_DIFFERENCES`]): they
    /// increase the result.
    pub written_off_over_reserve: Amount,
    /// Written-off debts that meet пп. 14.1.11, including those written off at the expense of the
    /// reserve, by the same acts (пп. 139.2.2 ред. Закону № 1797-VIII, РІ 2.2.3): they decrease the
    /// result.
    pub written_off_bad: Amount,
    /// The receivables written off to expenses outside the reserve (Дт 944 Кт 34–37) without an act
    /// «Списання безнадійної дебіторської заборгованості». Since 2017 any such write-off increases
    /// the result (пп. 139.2.1 абз. 3), so it is a part of `written_off_over_reserve` too. Not
    /// computed: the decrease of пп. 139.2.2, because the ledger does not say whether the debt meets
    /// пп. 14.1.11.
    pub written_off_directly: Amount,
    /// Not computed: receivables written off at the expense of the reserve (Дт 38 Кт 34–37) without
    /// such an act, because the decrease of пп. 139.2.2 needs to know whether the debt meets
    /// пп. 14.1.11.
    pub written_off_reserve_manually: Amount,
}

impl ReserveTaxDifferences {
    pub fn increase(&self) -> Amount {
        self.provisions_formed + self.doubtful_formed + self.written_off_over_reserve
    }

    pub fn decrease(&self) -> Amount {
        self.provisions_decrease() + self.doubtful_released + self.written_off_bad
    }

    /// РІ 2.2.1 + 2.2.1.1: the expenses covered from provisions and the decrease of provisions
    /// released to income (пп. 139.1.2 абз. 2, 3 ПКУ).
    pub fn provisions_decrease(&self) -> Amount {
        self.provisions_used + self.provisions_released
    }

    /// `increase − decrease`: the change of the financial result.
    pub fn net(&self) -> Amount {
        self.increase() - self.decrease()
    }
}

/// Differences of reserves and provisions for `from..=to` from the ledger (ПКУ ст. 139).
pub fn reserve_tax_differences(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<ReserveTaxDifferences> {
    let mut d = ReserveTaxDifferences::default();
    add_doubtful_reserve(ctx, org, from, to, &mut d)?;
    add_provisions(ctx, org, from, to, &mut d)?;
    let by_acts = add_write_off_acts(ctx, org, from, to, &mut d)?;
    if ctx.account(DOUBTFUL_EXPENSE)?.is_some() {
        let expensed: Amount = ctx
            .corr_turnovers(org, DOUBTFUL_EXPENSE, from, to)?
            .iter()
            .filter(|r| is_receivable(&r.corr))
            .map(|r| r.dr - r.cr)
            .sum();
        d.written_off_directly = expensed - by_acts.expense;
        if let Some((edition, _)) = DOUBTFUL_DEBT_DIFFERENCES.version(ctx, to)? {
            // The increase that does not depend on the signs of the debt: the entry has none.
            let (any_debt, _) = bad_debt_difference(
                edition,
                WrittenOffAgainst::Expenses,
                TaxBadDebt::Meets,
                d.written_off_directly,
            );
            d.written_off_over_reserve += any_debt;
        }
    }
    if ctx.account(DOUBTFUL_RESERVE)?.is_some() {
        // Дт 38 Кт 34–37: a write-off at the expense of the reserve (not the moves between the
        // articles of 38, not the release to income)
        let against: Amount = ctx
            .corr_turnovers(org, DOUBTFUL_RESERVE, from, to)?
            .iter()
            .filter(|r| is_receivable(&r.corr))
            .map(|r| r.dr - r.cr)
            .sum();
        d.written_off_reserve_manually = against - by_acts.reserve;
    }
    Ok(d)
}

/// The reserve of doubtful debts (38) formed and released.
fn add_doubtful_reserve(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Date,
    to: Date,
    d: &mut ReserveTaxDifferences,
) -> Result<()> {
    if ctx.account(DOUBTFUL_RESERVE)?.is_none() {
        return Ok(());
    }
    for r in ctx.corr_turnovers(org, DOUBTFUL_RESERVE, from, to)? {
        if is_expense(&r.corr) {
            d.doubtful_formed += r.cr - r.dr;
        } else if is_income(&r.corr) {
            d.doubtful_released += r.dr - r.cr;
        }
    }
    Ok(())
}

/// What a turnover of a provision with another account is for the differences of пп. 139.1.
enum ProvisionTurn {
    Formed,
    Released,
    Used,
}

impl ProvisionTurn {
    /// `None` for what gives no difference: the moves inside 47, the opening balance and the
    /// correction of a past year through 44 (НП(С)БО 6 п. 4).
    fn of(corr: &str) -> Option<Self> {
        if corr.starts_with(PROVISIONS)
            || corr.starts_with(acc::OPENING_BALANCES.code())
            || corr.starts_with(acc::RETAINED_EARNINGS.code())
            || corr.is_empty()
        {
            return None;
        }
        Some(if is_expense(corr) || is_asset_cost(corr) {
            ProvisionTurn::Formed
        } else if is_income(corr) {
            ProvisionTurn::Released
        } else {
            ProvisionTurn::Used
        })
    }
}

/// The provision for the restoration of land plots (478) in a year.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct LandRestoration {
    /// Created with the cost of an asset in the year (РІ 2.1.1).
    pub in_asset_cost: Amount,
    /// The use of the year (РІ 2.2.1) that the opening balance covers: the program does not know
    /// whether its creation increased the result.
    pub used_from_opening: Amount,
}

/// The provision for the restoration of land plots in the year `from..=to`. The oldest amounts are
/// used first, so the opening balance covers the use before the amounts created in the books do.
pub(super) fn land_restoration(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<LandRestoration> {
    if ctx.account(LAND_RESTORATION)?.is_none() {
        return Ok(LandRestoration::default());
    }
    let entries = ctx.gl_entries(&EntryQuery {
        org: Some(*org),
        to: Some(to),
        account: Some(LAND_RESTORATION.to_string()),
        ..Default::default()
    })?;

    let (mut opening, mut spent, mut used) = (Amount::ZERO, Amount::ZERO, Amount::ZERO);
    let mut in_asset_cost = Amount::ZERO;
    for stored in &entries {
        let e = &stored.entry;
        // The movement against the other account, as an increase of the provision.
        let (corr, formed) = if e.cr.starts_with(LAND_RESTORATION) {
            (e.dr.as_str(), e.amount)
        } else {
            (e.cr.as_str(), -e.amount)
        };
        let of_year = stored.moment.date >= from;
        match ProvisionTurn::of(corr) {
            None if corr.starts_with(acc::OPENING_BALANCES.code()) => opening += formed,
            Some(ProvisionTurn::Formed) if of_year && is_asset_cost(corr) => {
                in_asset_cost += formed;
            }
            Some(ProvisionTurn::Used) if of_year => used -= formed,
            Some(ProvisionTurn::Used | ProvisionTurn::Released) if !of_year => spent -= formed,
            _ => {}
        }
    }
    let left = (opening - spent).max_of(Amount::ZERO);
    Ok(LandRestoration {
        in_asset_cost,
        used_from_opening: used.max_of(Amount::ZERO).min_of(left),
    })
}

/// The provisions (47) formed, used and released, without those of the payroll.
fn add_provisions(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Date,
    to: Date,
    d: &mut ReserveTaxDifferences,
) -> Result<()> {
    if ctx.account(PROVISIONS)?.is_none() {
        return Ok(());
    }
    for r in ctx.corr_turnovers(org, PROVISIONS, from, to)? {
        if PAYROLL_PROVISIONS.contains(&r.account.as_str()) {
            continue;
        }
        match ProvisionTurn::of(&r.corr) {
            Some(ProvisionTurn::Formed) => d.provisions_formed += r.cr - r.dr,
            Some(ProvisionTurn::Released) => d.provisions_released += r.dr - r.cr,
            Some(ProvisionTurn::Used) => d.provisions_used += r.dr - r.cr,
            None => {}
        }
    }
    Ok(())
}

/// The balances of the reserves whose use or decrease lowers the object of taxation (ПКУ ст. 139).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReserveBalances {
    /// The provisions for future expenses (пп. 139.1).
    pub provisions: Amount,
    /// The reserve for doubtful debts (пп. 139.2): the receivables are in the balance sheet less the
    /// reserve (НП(С)БО 10 п. 7), their tax base is the full amount.
    pub doubtful: Amount,
}

impl ReserveBalances {
    pub fn total(self) -> Amount {
        self.provisions + self.doubtful
    }
}

/// The reserves on `at` that give the differences of пп. 139.1 and 139.2: the provisions without
/// those of the payroll ([`PAYROLL_PROVISIONS`]), and the reserve for doubtful debts.
pub(super) fn reserves_on(ctx: &ReadCtx<'_>, org: &Id, at: MomentBound) -> Result<ReserveBalances> {
    let mut provisions = -net_or_zero(ctx, org, PROVISIONS, at)?;
    for account in PAYROLL_PROVISIONS {
        provisions += net_or_zero(ctx, org, account, at)?;
    }
    let doubtful = -net_or_zero(ctx, org, DOUBTFUL_RESERVE, at)?;

    Ok(ReserveBalances {
        provisions: provisions.max_of(Amount::ZERO),
        doubtful: doubtful.max_of(Amount::ZERO),
    })
}

/// The reserves on `at` that give a deductible temporary difference (НП(С)БО 17 п. 3, 8): those of
/// [`reserves_on`] without the restoration of land plots.
pub(super) fn deductible_reserves(
    ctx: &ReadCtx<'_>,
    org: &Id,
    at: MomentBound,
) -> Result<ReserveBalances> {
    let mut reserves = reserves_on(ctx, org, at)?;
    let land = (-net_or_zero(ctx, org, LAND_RESTORATION, at)?).max_of(Amount::ZERO);
    reserves.provisions = (reserves.provisions - land).max_of(Amount::ZERO);
    Ok(reserves)
}

/// The receivables that the acts «Списання безнадійної дебіторської заборгованості» write off.
#[derive(Default)]
struct WrittenOffByActs {
    /// At the expense of the period.
    expense: Amount,
    /// At the expense of the reserve.
    reserve: Amount,
}

/// The differences of the acts of the write-off of bad debts: the edition of пп. 139.2 is the one on
/// the date of each act.
fn add_write_off_acts(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Date,
    to: Date,
    d: &mut ReserveTaxDifferences,
) -> Result<WrittenOffByActs> {
    let mut by_acts = WrittenOffByActs::default();
    for w in written_off(ctx, org, from, to)? {
        let against = match w.source {
            WriteoffSource::Reserve => {
                by_acts.reserve += w.amount;
                WrittenOffAgainst::Reserve
            }
            WriteoffSource::Expense => {
                by_acts.expense += w.amount;
                WrittenOffAgainst::Expenses
            }
        };
        let tax_bad = if w.sign.is_bad() {
            TaxBadDebt::Meets
        } else {
            TaxBadDebt::DoesNot
        };
        // Before the first edition (01.01.2015), the program knows no write-off difference.
        let Some((edition, _)) = DOUBTFUL_DEBT_DIFFERENCES.version(ctx, w.date)? else {
            continue;
        };
        let (up, down) = bad_debt_difference(edition, against, tax_bad, w.amount);
        d.written_off_over_reserve += up;
        d.written_off_bad += down;
    }
    Ok(by_acts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corresponding_accounts_of_reserves() {
        // expenses: production costs, class 8, class 9; inventory of class 2 is not an expense
        for corr in ["231", "23", "85", "93", "944", "92"] {
            assert!(is_expense(corr), "{corr}");
        }
        for corr in ["201", "22", "281", "361", "631", "719"] {
            assert!(!is_expense(corr), "{corr}");
        }
        assert!(is_income("719") && is_income("791") && !is_income("944"));
    }

    #[test]
    fn reserve_differences_sum_up() {
        let a = |s: &str| -> Amount { s.parse().unwrap() };
        let d = ReserveTaxDifferences {
            provisions_formed: a("5000"),
            provisions_used: a("2000"),
            doubtful_formed: a("7400"),
            doubtful_released: a("1000"),
            provisions_released: a("300"),
            written_off_directly: a("700"),
            written_off_over_reserve: a("50"),
            written_off_bad: a("80"),
            written_off_reserve_manually: a("90"),
        };
        // + 5 000 + 7 400 + 50 (РІ 2.1.3) = 12 450; − 2 000 − 300 (пп. 139.1.2 абз. 3) − 1 000
        // − 80 (РІ 2.2.3) = 3 380; 700 and 90 are only named by the warnings: the part of 700 that
        // increases the result is in `written_off_over_reserve`
        assert_eq!(d.increase(), a("12450"));
        assert_eq!(d.decrease(), a("3380"));
        assert_eq!(d.provisions_decrease(), a("2300"));
        assert_eq!(d.net(), a("9070"));
    }
}
