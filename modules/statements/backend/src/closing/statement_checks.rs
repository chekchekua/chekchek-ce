//! The statement checks run at the year-end closing (`YearCloseCheck::check`) and by the method
//! `statements.check`: B1 (the balance sheet balances) and X2 (line 2350 equals the change of 44
//! with the distributions of the profit).

use chrono::NaiveDate;
use module_sdk_ledger::closing::gl::acc;
use module_sdk_ledger::format::money;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::AccountCard;

use crate::model::forms::{bs, is};
use crate::queries::compute;
use crate::queries::run::{StatementPeriod, pre_start_result};
use crate::queries::totals::{compute_balance_sheet, compute_income_statement};
use crate::rules::notices::StatementsNotice as N;

/// Control checks of the statements for `from..=to` used by the closing of the year:
/// * the balance sheet balances at the end of `to` (an imbalance explained by account 00 is a
///   warning about unbalanced opening entries; B1, B9);
/// * line 2350 equals the change of 44 for the period with the distributions of the profit and the
///   results of the earlier months (X2, [`RetainedChange`]), when the result is fully closed to 44
///   at the end of the period.
pub fn statement_checks(
    ctx: &dyn PostingReads,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<Diagnostic>> {
    let mut out = vec![balance_check(ctx, org, to)?];
    let profit = compute_income_statement(ctx, org, from, to)?.line(&is::NET_RESULT);
    out.push(
        if result_is_closed(ctx, org, to)? {
            net_result_check(ctx, org, StatementPeriod { from, to }, profit)?
        } else {
            Notice::new(
                N::Line2350NotApplicable,
                "Контроль «рядок 2350 = зміна рахунку 44» не застосовується: фінансовий результат періоду ще не закрито на рахунок 44",
            )
            .into()
        },
    );
    Ok(out)
}

/// B1, B9: the balance sheet at the end of `to` balances, or account 00 explains the difference.
fn balance_check(ctx: &dyn PostingReads, org: &Id, to: NaiveDate) -> Result<Diagnostic> {
    let bs = compute_balance_sheet(ctx, org, to)?;
    let (assets, liabilities) = (bs.line(&bs::ASSETS), bs.line(&bs::EQUITY_AND_LIABILITIES));
    let bs_link = crate::reports::balance_sheet::link(org, to);
    if assets == liabilities {
        let balanced = Notice::new(
            N::BalanceOk,
            format!(
                "Баланс на {}: актив = пасив = {}",
                module_sdk_ledger::kernel::format_date_ua(to),
                money(assets)
            ),
        );
        return Ok(balanced.link(bs_link).into());
    }
    // An imbalance other than the balance of 00 is unreachable: every entry is double, an
    // off-balance account never corresponds with a balance sheet account (the check of the
    // manual operation) and every account of the chart has a line of the balance sheet.
    if (assets - liabilities) != -bs.opening_account {
        return Err(Error::internal(format!(
            "баланс на {}: актив {} ≠ пасив {}, і сальдо рахунку 00 цього не пояснює",
            module_sdk_ledger::kernel::format_date_ua(to),
            money(assets),
            money(liabilities)
        )));
    }
    let unbalanced = Notice::new(
        N::BalanceOpeningUnbalanced,
        format!(
            "Баланс на {}: актив {} ≠ пасив {} через сальдо рахунку 00 ({})",
            module_sdk_ledger::kernel::format_date_ua(to),
            money(assets),
            money(liabilities),
            money(bs.opening_account)
        ),
    )
    .cause("Введені залишки не збалансовані: допоміжний рахунок 00 має сальдо");
    Ok(unbalanced.link(bs_link).into())
}

/// Whether the income and the expenses are closed at the end of `date`: classes 7 and 9 have no
/// balance.
fn result_is_closed(ctx: &dyn PostingReads, org: &Id, date: NaiveDate) -> Result<bool> {
    let at = MomentBound::end_of_day(date);
    let rows = ctx.account_balance(org, &AccountQuery::new(""), at)?;
    Ok(rows
        .iter()
        .all(|r| r.net().is_zero() || !r.account.starts_with(['7', '9'])))
}

/// X2: what line 2350 must be equal to, from the entries of 44.
struct RetainedChange {
    /// The change of 44 in the period without the opening balances entered in it (Дт 00 Кт 44 is
    /// the state on the opening day, not a profit).
    moved: Amount,
    /// The distributions of the profit: Дт 44 against anything but 44 and 79.
    distributed: Amount,
    /// The result that was already on classes 7, 9 and 79 at the beginning of the period or came
    /// there with the opening balances: the closing moved it to 44 together with the result of the
    /// period.
    brought_in: Amount,
    /// The result of the months before the start of the books that line 2350 includes. It is in the
    /// opening balances, so 44 did not change by it.
    before_start: Amount,
}

impl RetainedChange {
    fn of(ctx: &dyn PostingReads, org: &Id, period: StatementPeriod) -> Result<Self> {
        let mut change = Self {
            moved: Amount::ZERO,
            distributed: Amount::ZERO,
            brought_in: result_brought_in(ctx, org, period)?,
            before_start: Amount::ZERO,
        };
        if let Some(pre) = compute::pre_start_of(ctx, org, period.from, period.to)? {
            change.before_start = pre_start_result(&pre);
        }
        if ctx.account(acc::RETAINED)?.is_none() {
            return Ok(change);
        }

        let retained = module_sdk_ledger::acc::RETAINED_EARNINGS;
        for r in ctx.movement_turnovers(org, &retained.account(), period.from, period.to)? {
            if r.corr().starts_with(retained.code()) {
                continue;
            }
            change.moved += r.cr() - r.dr();
            if !r.corr().starts_with(acc::RESULT) {
                change.distributed += r.dr() - r.cr();
            }
        }
        Ok(change)
    }

    /// The result of the period by the entries of 44.
    fn result(&self) -> Amount {
        self.moved + self.distributed - self.brought_in + self.before_start
    }

    /// The parts besides the change of 44, for the text of the control.
    fn note(&self) -> String {
        let parts: Vec<String> = [
            (
                self.distributed,
                "розподілу прибутку",
                " (дивіденди, резервний капітал)",
            ),
            (
                self.brought_in,
                "результату",
                ", який на початок періоду вже був на рахунку 79",
            ),
            (
                self.before_start,
                "результату місяців до початку обліку",
                "",
            ),
        ]
        .into_iter()
        .filter(|(amount, _, _)| !amount.is_zero())
        .map(|(amount, what, more)| format!("{what} {}{more}", money(amount)))
        .collect();
        if parts.is_empty() {
            String::new()
        } else {
            format!(" з урахуванням {}", parts.join(", "))
        }
    }
}

/// The credit balance of classes 7 and 9 before the period with the opening balances entered on
/// them in the period.
fn result_brought_in(ctx: &dyn PostingReads, org: &Id, period: StatementPeriod) -> Result<Amount> {
    let of_result = |account: &str| account.starts_with(['7', '9']);
    let before = MomentBound::end_of_day(dates::prev_day(period.from));
    let balance: Amount = ctx
        .account_balance(org, &AccountQuery::new(""), before)?
        .iter()
        .filter(|r| of_result(&r.account))
        .map(|r| -r.net())
        .sum();
    if ctx.account(acc::OPENING)?.is_none() {
        return Ok(balance);
    }

    // Дт 00 Кт 79 is a credit balance of 79.
    let entered: Amount = ctx
        .corr_turnovers(org, acc::OPENING, period.from, period.to)?
        .iter()
        .filter(|r| of_result(&r.corr))
        .map(|r| r.dr - r.cr)
        .sum();
    Ok(balance + entered)
}

/// X2: line 2350 against the change of 44 over the period.
fn net_result_check(
    ctx: &dyn PostingReads,
    org: &Id,
    period: StatementPeriod,
    profit: Amount,
) -> Result<Diagnostic> {
    let change = RetainedChange::of(ctx, org, period)?;
    let link = Link::Report {
        code: AccountCard::CODE.into(),
        params: crate::reports::drill::account_card_params(
            org,
            period.from,
            period.to,
            &module_sdk_ledger::acc::RETAINED_EARNINGS.account(),
        ),
    };
    let (moved, note) = (money(change.moved), change.note());
    if change.result() != profit {
        return Ok(Notice::new(
            N::Line2350Mismatch,
            format!(
                "Рядок 2350 «Чистий прибуток (збиток)» {} не дорівнює зміні рахунку 44 за період {moved}{note} (різниця {})",
                money(profit),
                money(profit - change.result())
            ),
        )
        .cause("Дохід чи витрату проведено прямо на рахунок 79 або 44, повз рахунки класів 7 і 9, з яких складається звіт")
        .link(link)
        .into());
    }

    Ok(Notice::new(
        N::Line2350Ok,
        format!(
            "Рядок 2350 «Чистий прибуток (збиток)» {} дорівнює зміні рахунку 44 за період {moved}{note}",
            money(profit)
        ),
    )
    .link(link)
    .into())
}
