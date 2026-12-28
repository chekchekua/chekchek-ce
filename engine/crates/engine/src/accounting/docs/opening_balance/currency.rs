//! The currency of the balances of money and of accounts: that of the holder (a bank account, a cash
//! desk) or of the contract, not a second choice of the accountant. Without it a balance of a
//! currency account went to 311 in hryvnias, and its amount in the currency was lost (Закон
//! № 996-XIV ст. 9 ч. 3; Інструкція № 291 рах. 30, 31).

use kernel::{CurAmount, Id};
use serde_json::Value;

use super::{
    AccountLine, AccountLineDraft, CASH, CashKind, CashLine, CashLineDraft, SUB_PREFIX, row_subs,
};
use crate::accounting::cash::{BankAccountData, CashDeskData};
use crate::accounting::docs::{path, row_msg};
use crate::accounting::fx;
use crate::accounts::Chart;
use crate::app::CoreBuilder;
use crate::core_catalogs::ContractData;
use crate::ctx::ReadCtx;
use crate::error::{FieldError, Result};
use crate::kinds::{BankAccount, CashDesk, Contract, Currency};
use crate::meta::derived::{DeriveScope, or_gone};
use crate::posting::{BoundedReads, PostingReads};
use crate::typed::{Account, Kind, Ref, TypedRow};

/// The catalogs whose card sets the currency of a balance.
const WITH_CURRENCY: &[&str] = &[Contract::CODE, BankAccount::CODE, CashDesk::CODE];

/// The foreign currency on the card `id` of a catalog of [`WITH_CURRENCY`]; `None` for the hryvnia.
fn currency_of_card(
    ctx: &dyn BoundedReads,
    catalog: &str,
    id: &Id,
) -> Result<Option<Ref<Currency>>> {
    let Some(card) = ctx.catalog_item_opt(id)? else {
        return Ok(None);
    };
    let currency = if catalog == Contract::CODE {
        card.data.read(ContractData::F.currency)?
    } else if catalog == BankAccount::CODE {
        card.data.read(BankAccountData::F.currency)?
    } else {
        card.data.read(CashDeskData::F.currency)?
    };
    let foreign = fx::foreign_code(ctx, currency.map(|c| c.id()))?.is_some();
    Ok(currency.filter(|_| foreign))
}

/// The foreign currency that the analytics of an account row set.
fn currency_of_analytics(
    ctx: &dyn BoundedReads,
    chart: &Chart,
    account: &str,
    subs: &[Option<String>; 3],
) -> Result<Option<Ref<Currency>>> {
    let Some(account) = chart.get(account) else {
        return Ok(None);
    };
    for (kind, value) in account.subconto.iter().zip(subs) {
        if !WITH_CURRENCY.contains(&kind.as_str()) {
            continue;
        }
        if let Some(id) = crate::stored_id(value.as_deref(), "аналітика рядка залишків")?
            && let Some(currency) = currency_of_card(ctx, kind, &id)?
        {
            return Ok(Some(currency));
        }
    }
    Ok(None)
}

/// The bank account or the cash desk of a money row, with its catalog.
fn holder_of(line: &CashLineDraft) -> Option<(&'static str, Id)> {
    match line.kind? {
        CashKind::Bank => line.bank_account.map(|r| (BankAccount::CODE, r.id())),
        CashKind::Cash => line.cash_desk.map(|r| (CashDesk::CODE, r.id())),
    }
}

/// The rule of the derived «Валюта» of a money row ([`of_holder`]).
pub(super) const HOLDER_RULE: &str = "opening.holderCurrency";

/// The rule of the derived «Валюта» of a row of «Залишки на рахунках» ([`of_account_row`]).
pub(super) const ANALYTICS_RULE: &str = "opening.analyticsCurrency";

/// Registers the rules of the derived currencies of «Введення залишків».
pub(crate) fn register(app: &mut CoreBuilder<'_>) {
    app.derive_rule(HOLDER_RULE, or_gone(of_holder))
        .derive_rule(ANALYTICS_RULE, or_gone(of_account_row));
}

fn reference(currency: Option<Ref<Currency>>) -> Option<Value> {
    currency.map(|c| Value::String(c.id().to_string()))
}

/// The derived currency of a money row: the one on the card of its bank account or cash desk.
fn of_holder(ctx: &ReadCtx<'_>, scope: &DeriveScope<'_>) -> Result<Option<Value>> {
    let f = CashLine::F;
    let kind = scope.value(f.kind).and_then(Value::as_str);
    let (catalog, field) = if kind == Some(CashKind::Bank.code()) {
        (BankAccount::CODE, f.bank_account.name())
    } else if kind == Some(CashKind::Cash.code()) {
        (CashDesk::CODE, f.cash_desk.name())
    } else {
        return Ok(None);
    };
    let Some(holder) = scope.id(field) else {
        return Ok(None);
    };
    Ok(reference(currency_of_card(ctx, catalog, &holder)?))
}

/// The derived currency of a row of «Залишки на рахунках» with an amount in a currency, on an
/// account kept in currencies: the one that its analytics name.
fn of_account_row(ctx: &ReadCtx<'_>, scope: &DeriveScope<'_>) -> Result<Option<Value>> {
    let f = AccountLine::F;
    let (Some(row), Some(account), Some(_)) = (
        scope.row,
        scope.value(f.account).and_then(Value::as_str),
        scope.value(f.cur_amount),
    ) else {
        return Ok(None);
    };
    let reads: &dyn PostingReads = ctx;
    let chart = reads.chart()?;
    if chart.get(account).is_none_or(|a| !a.currency) {
        return Ok(None);
    }
    let subs = row_subs(row, SUB_PREFIX)?;
    Ok(reference(currency_of_analytics(
        ctx, &chart, account, &subs,
    )?))
}

/// An amount in a currency without the currency would be dropped, so the row must name it. The one
/// exception is a contract in a currency on an account kept in hryvnias (an advance on 371): the
/// settlements keep the amount in the currency of the contract.
pub(super) fn lost_in_account_row(
    ctx: &dyn BoundedReads,
    chart: &Chart,
    line: &AccountLineDraft,
) -> Result<Option<(&'static str, String)>> {
    let typed = line.cur_amount.is_some_and(|c| !c.amount().is_zero());
    if !typed || line.currency.is_some() {
        return Ok(None);
    }

    let (code, subs) = (line.account_code(), line.subs());
    let by_contract = chart
        .get(code)
        .is_some_and(|a| !a.currency && a.subconto.iter().any(|k| k == Contract::CODE));
    if by_contract && currency_of_analytics(ctx, chart, code, &subs)?.is_some() {
        return Ok(None);
    }
    Ok(Some((
        AccountLine::F.currency.name(),
        "вкажіть валюту: суму у валюті введено, а валюту — ні".to_string(),
    )))
}

/// A money row in a currency has its amount in it.
pub(super) fn check_cash_amount(
    ctx: &dyn BoundedReads,
    i: usize,
    line: &CashLineDraft,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    if line.is_zero() || line.cur_amount.is_some_and(CurAmount::is_positive) {
        return Ok(());
    }
    let row = fx::currency_code(ctx, line.currency.map(|c| c.id()))?;
    if fx::is_foreign(&row) {
        errors.push(FieldError::new(
            path(CASH.name(), i, CashLine::F.cur_amount.name()),
            row_msg(CASH.label(), i, "вкажіть суму у валюті"),
        ));
    }
    Ok(())
}

/// The checks of the currency of a money row: the row is in the currency of its holder, on an
/// account that keeps this currency.
pub(super) fn check_cash(
    ctx: &dyn BoundedReads,
    chart: &Chart,
    i: usize,
    line: &CashLineDraft,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = CashLine::F;
    let mut error = |field: &str, text: &str| {
        errors.push(FieldError::new(
            path(CASH.name(), i, field),
            row_msg(CASH.label(), i, text),
        ));
    };
    if line.is_zero() {
        return Ok(());
    }

    let row = fx::currency_code(ctx, line.currency.map(|c| c.id()))?;
    if let Some((_, holder)) = holder_of(line)
        && let Some(card) = ctx.catalog_item_opt(&holder)?
    {
        let own = fx::currency_of(ctx, &card)?;
        if own != row {
            error(
                f.currency.name(),
                &format!(
                    "валюта рядка {row} не збігається з валютою картки «{}» ({own})",
                    card.name
                ),
            );
        }
    }

    let foreign = fx::is_foreign(&row);
    let other = |c: CurAmount| !c.amount().is_zero() && Some(c.amount()) != line.amount;
    if !foreign && line.cur_amount.is_some_and(other) {
        error(
            f.cur_amount.name(),
            "залишок у гривні: суму у валюті не вказують",
        );
    }

    let account = line.account.as_ref().map(Account::code);
    if let Some(account) = account.and_then(|code| chart.get(code))
        && account.currency != foreign
    {
        let text = if foreign {
            format!(
                "рахунок {} — гривневий, а залишок у валюті {row}",
                account.code
            )
        } else {
            format!("рахунок {} — валютний, а залишок у гривні", account.code)
        };
        error(f.account.name(), &text);
    }
    Ok(())
}
