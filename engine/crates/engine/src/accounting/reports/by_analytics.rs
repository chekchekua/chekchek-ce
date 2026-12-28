//! The detail by analytic types in the reports of the core: «Деталізація» of the trial balance and
//! the levels of «Аналіз аналітики», grouped by one expression of the analytics
//! ([`crate::platform::ledger::query::Expr::Analytic`]). A kind in a subconto slot of an account
//! and the same type on the cost object, in the set of dimensions of a side or derived from the
//! analytics of the account are one value, so «Підрозділ» of 23 (a slot) and of 92 (a set) is one
//! column. The figures come from [`ReadCtx::analytic_figures`] (the fold `BY_ANALYTICS` by whole
//! months where it serves). A row leaves out the internal turnovers of an allocation whose two
//! sides fall into it ([`ReadCtx::allocation_value_pairs`]).

use std::collections::{BTreeMap, BTreeSet};

use kernel::{Amount, Id};

use super::base::{AccountDetail, Level, Saldo, SaldoMap};
use crate::accounts::Chart;
use crate::ctx::ReadCtx;
use crate::error::Result;
use crate::platform::analytics::{AnalyticTypeCode, Ceiling};
use crate::platform::ledger::accounts::AccountKind;
use crate::platform::ledger::analytics_read::{CarrierFigures, SideHas, ValueKey, ValueRead};

/// Whether a side of the leaf account `account` may carry a value of the type `kind`. It may if the
/// kind is a subconto of the account, or if the ceiling of the core admits the analytics R on its
/// sides: the cost object and the sets (`CostObject`, `Dimensions`) or the derived dimensions
/// (`DerivedOnly`). The sides of `Transit` and `None` carry none.
pub(super) fn may_carry(chart: &Chart, account: &str, kind: &str) -> bool {
    let Some(acc) = chart.get(account) else {
        return false;
    };
    acc.subconto_index(kind).is_some()
        || matches!(
            crate::accounting::analytics::ceiling::ceiling(chart, account),
            Ceiling::CostObject | Ceiling::Dimensions | Ceiling::DerivedOnly
        )
}

/// [`may_carry`] for an account with its sub-accounts.
pub(super) fn may_carry_under(chart: &Chart, account: &str, kind: &str) -> bool {
    chart
        .subtree(account)
        .iter()
        .any(|a| may_carry(chart, &a.code, kind))
}

/// Whether the values of the type keep no balance: a turnover-only subconto kind (a cash flow
/// item) or a type «Лише обороти».
pub(super) fn turnover_only(ctx: &ReadCtx<'_>, code: &str) -> Result<bool> {
    if ctx.app().subconto_kind(code).is_some() {
        return Ok(ctx.app().is_turnover_only(code));
    }
    let item = crate::accounting::analytics::types::type_item(ctx, code)?;
    Ok(item.is_some_and(|i| {
        i.data.get("balanceMode").and_then(|v| v.as_str())
            == Some(crate::accounting::analytics::types::BalanceKind::TurnoverOnly.code())
    }))
}

/// The levels of a detail by types: `levels[k - 1]` is level `k` per (leaf account, the values of
/// its first `k` levels). The levels of every account read are kept too.
pub(super) struct ValueDetail {
    pub(super) levels: Vec<SaldoMap>,
    pub(super) details: BTreeMap<String, AccountDetail>,
}

/// Details the leaf accounts `accounts` by the types `kinds` (in their order, at most three) of the
/// sides that carry every one of `has`, for `from..=to`. With `leave_out_internal`, a row does not
/// show the internal turnovers of an allocation that has both sides in it.
///
/// The levels of an account are the kinds it has: its own subconto (with the position for the
/// drill-down), or a type that its ceiling admits and some side read carries (an account with no
/// side that carries the type is not detailed by it, just like an account without the subconto).
/// The balance of a row is its net balance split by the kind of the account; an active-passive
/// account is expanded by its subconto (without the turnover-only kinds), its currency and the
/// values, as the trial balance expands it by its subconto.
pub(super) fn value_detail(
    ctx: &ReadCtx<'_>,
    org: &Id,
    accounts: &[String],
    kinds: &[String],
    has: &[SideHas],
    (from, to): (kernel::Date, kernel::Date),
    leave_out_internal: bool,
) -> Result<ValueDetail> {
    let chart = ctx.chart()?;
    let codes: Vec<AnalyticTypeCode> = kinds
        .iter()
        .map(|k| AnalyticTypeCode::parse(k))
        .collect::<std::result::Result<_, _>>()
        .map_err(crate::error::Error::internal)?;
    let figures = ctx.analytic_figures(
        org,
        ValueRead {
            accounts,
            codes: &codes,
            has,
        },
        from,
        to,
    )?;
    let flows: Vec<bool> = kinds
        .iter()
        .map(|k| turnover_only(ctx, k))
        .collect::<Result<_>>()?;
    let picks = level_picks(&chart, accounts, kinds, &flows, &figures);
    let depth = kinds.len().min(3);
    let mut levels: Vec<SaldoMap> = level_rows(ctx, &chart, depth, &picks, &flows, &figures)
        .into_iter()
        .map(|rows| {
            rows.into_iter()
                .map(|((account, key), row)| {
                    let kind = match chart.get(&account) {
                        Some(a) => a.kind,
                        // An account outside the chart shows both balances.
                        None => AccountKind::ActivePassive,
                    };
                    ((account, key), row.saldo(kind))
                })
                .collect()
        })
        .collect();
    if leave_out_internal {
        // Look up the pairs only for the accounts with an internal turnover in the figures read.
        let internal: Vec<String> = figures
            .iter()
            .filter(|(_, f)| f.alloc_dr != 0 || f.alloc_cr != 0)
            .map(|((account, ..), _)| account.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        for ((account, dr, cr), amount) in
            ctx.allocation_value_pairs(org, &internal, &codes, from, to)?
        {
            let Some(picks) = picks.get(&account) else {
                continue;
            };
            let amount = Amount::from_scaled(amount);
            for (k, level) in levels.iter_mut().enumerate() {
                let group = picks.group(&dr, k + 1);
                if group != picks.group(&cr, k + 1) {
                    continue;
                }
                if let Some(s) = level.get_mut(&(account.clone(), group)) {
                    s.turn_dr -= amount;
                    s.turn_cr -= amount;
                }
            }
        }
    }
    let details = picks.into_iter().map(|(a, p)| (a, p.detail)).collect();
    Ok(ValueDetail { levels, details })
}

/// The levels of one account and the indexes of their kinds in `kinds`.
struct LevelPicks {
    detail: AccountDetail,
    kinds: Vec<usize>,
}

impl LevelPicks {
    /// The values of the first `k` levels.
    fn group(&self, values: &[Option<String>], k: usize) -> [Option<String>; 3] {
        let mut group: [Option<String>; 3] = Default::default();
        for (slot, i) in group.iter_mut().zip(self.kinds.iter().take(k)) {
            *slot = values.get(*i).cloned().flatten();
        }
        group
    }
}

/// The levels of every account: the kinds it has, in their order.
fn level_picks(
    chart: &Chart,
    accounts: &[String],
    kinds: &[String],
    flows: &[bool],
    figures: &BTreeMap<ValueKey, CarrierFigures>,
) -> BTreeMap<String, LevelPicks> {
    // The kinds that a side of an account carries a value of (by their index in `kinds`).
    let mut valued: BTreeSet<(&str, usize)> = BTreeSet::new();
    for (account, _, _, values) in figures.keys() {
        for (i, v) in values.iter().enumerate() {
            if v.is_some() {
                valued.insert((account, i));
            }
        }
    }
    let mut out = BTreeMap::new();
    for account in accounts {
        let Some(acc) = chart.get(account) else {
            continue;
        };
        let mut levels = Vec::new();
        let mut picked = Vec::new();
        for (i, kind) in kinds.iter().enumerate().take(3) {
            let level = match acc.subconto_index(kind) {
                Some(p) if p < 3 => Level::Slot(p),
                Some(_) => continue,
                None if may_carry(chart, account, kind)
                    && valued.contains(&(account.as_str(), i)) =>
                {
                    Level::Type(kind.clone())
                }
                None => continue,
            };
            levels.push(level);
            picked.push(i);
        }
        let flow_from = match picked.iter().position(|i| flows[*i]) {
            Some(first) => first,
            // With no turnover-only kind, every level keeps its balance.
            None => picked.len(),
        };
        let picks = LevelPicks {
            detail: AccountDetail { levels, flow_from },
            kinds: picked,
        };
        out.insert(account.clone(), picks);
    }
    out
}

/// What an active-passive account is expanded by: its subconto, its currency and the values,
/// without the turnover-only kinds.
type Expansion = ([Option<String>; 3], Option<String>, Vec<Option<String>>);

/// A row of a level: its turnovers and the net balances (opening, closing) of its expansions.
#[derive(Default)]
struct LevelRow {
    turn_dr: i64,
    turn_cr: i64,
    nets: BTreeMap<Expansion, (i64, i64)>,
}

impl LevelRow {
    /// The row of an account of `kind`: the balance of an active-passive one is the sum of its
    /// expansions by side, that of any other account is its net balance.
    fn saldo(&self, kind: AccountKind) -> Saldo {
        let split = |net: i64| crate::gl::split_balance(kind, Amount::from_scaled(net));
        let by_side = |nets: Vec<i64>| -> (Amount, Amount) {
            if kind != AccountKind::ActivePassive {
                return split(nets.into_iter().sum());
            }
            nets.into_iter()
                .map(split)
                .fold((Amount::ZERO, Amount::ZERO), |sum, (dr, cr)| {
                    (sum.0 + dr, sum.1 + cr)
                })
        };
        let (open_dr, open_cr) = by_side(self.nets.values().map(|n| n.0).collect());
        let (close_dr, close_cr) = by_side(self.nets.values().map(|n| n.1).collect());
        Saldo {
            open_dr,
            open_cr,
            turn_dr: Amount::from_scaled(self.turn_dr),
            turn_cr: Amount::from_scaled(self.turn_cr),
            close_dr,
            close_cr,
        }
    }
}

/// The rows of one level by the account and the values of its first levels.
type LevelRows = BTreeMap<(String, [Option<String>; 3]), LevelRow>;

/// The figures summed by the rows of each of the `depth` levels.
fn level_rows(
    ctx: &ReadCtx<'_>,
    chart: &Chart,
    depth: usize,
    picks: &BTreeMap<String, LevelPicks>,
    flows: &[bool],
    figures: &BTreeMap<ValueKey, CarrierFigures>,
) -> Vec<LevelRows> {
    let mut rows: Vec<LevelRows> = (0..depth).map(|_| LevelRows::new()).collect();
    for ((account, subs, currency, values), f) in figures {
        let (Some(acc), Some(picks)) = (chart.get(account), picks.get(account)) else {
            continue;
        };
        let mut expand_subs = subs.clone();
        for (i, kind) in acc.subconto.iter().enumerate().take(3) {
            if ctx.app().is_turnover_only(kind) {
                expand_subs[i] = None;
            }
        }
        let expand_values: Vec<Option<String>> = values
            .iter()
            .zip(flows)
            .map(|(v, flow)| if *flow { None } else { v.clone() })
            .collect();
        let expansion = (expand_subs, currency.clone(), expand_values);
        for (k, level) in rows.iter_mut().enumerate().take(picks.kinds.len()) {
            let key = (account.clone(), picks.group(values, k + 1));
            let row = level.entry(key).or_default();
            row.turn_dr += f.turn_dr;
            row.turn_cr += f.turn_cr;
            let net = row.nets.entry(expansion.clone()).or_default();
            net.0 += f.open;
            net.1 += f.close();
        }
    }
    rows
}
