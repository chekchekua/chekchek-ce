//! «Акт звірки взаєморозрахунків» (`trade.reconciliation_act`).
//!
//! Columns are from our side. Debit is what increases the counterparty's debt to us or decreases
//! ours to it (our shipments, our payments, our returns to it as a supplier). Credit is the
//! opposite (its payments, its deliveries, its returns to us). Opening and closing balances net the
//! customer and supplier settlements: a positive one means the counterparty owes us (debit).
//!
//! **Currency** (an act «у валюті договору й у гривні» for the auditor of a nonresident). When the
//! settlements of the act are in one foreign currency (that of the contract in the parameters, or
//! of every contract of the counterparty with balances or movements in the period), the act also
//! has the columns `curDebit` / `curCredit` and the totals `curOpeningBalance` /
//! `curClosingBalance` in that currency (`curAmount` of `settlements`; Інструкція № 291 субрах.
//! 362, 632 are kept in hryvnias and in the currency of the contract). The hryvnia columns stay
//! because they include the exchange differences (П(С)БО 21 п. 7–8), which have no currency amount.
//!
//! **The overpayment demanded back**: from the date of «Вимога про повернення переплати», a buyer's
//! overpayment under a sale contract in a currency sits on 685 by the counterparty and the
//! contract, outside the register, although it is still our debt to the buyer under that contract.
//! So the act takes 685 of such contracts along with the register ([`demanded_balances`],
//! [`demanded_lines`]): its balance, the refund from it and its exchange differences are rows of
//! the act. The demand itself only moves the debt from 681 to 685 and nets to nothing in the act,
//! so its two rows are left out.

pub mod print {
    pub mod reconciliation_act;
}

use std::collections::BTreeSet;

use chrono::NaiveDate;
use module_sdk_ledger::core_catalogs::ContractData;
use module_sdk_ledger::kernel::{CurAmount, Currency};
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::PeriodParams;
use module_sdk_ledger::report::params::read;
use module_sdk_ledger::report::{ColumnKey, period_subtitle};
use module_sdk_ledger::settlements::{SettlementRecord, Side};
use module_sdk_ledger::typed::{FieldSet, Kind, Ref, ReportParams, TypedRow};
use serde::{Deserialize, Serialize};

use super::RECONCILIATION_ACT;
use crate::rules::notices::TradeNotice;
use crate::rules::reconciliation_act::OUTSIDE;

pub struct ReconciliationAct;

/// The parameters of the act: the period, the counterparty and its contract.
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct ActParams {
    #[field(flatten)]
    pub period: PeriodParams,
    #[field(label = "Контрагент")]
    pub counterparty: Ref<Counterparty>,
    #[field(
        label = "Договір",
        hint = "Порожнє — за всіма договорами контрагента",
        meta = contract_of_counterparty
    )]
    pub contract: Option<Ref<Contract>>,
}

/// A contract of the chosen counterparty only, of any kind: the act covers sales and purchases
/// alike. A contract binds its parties (ЦКУ ст. 626).
fn contract_of_counterparty(f: FieldMeta) -> FieldMeta {
    f.choice(
        ChoiceParam::field("counterparty", ActParams::F.counterparty.name())
            .message("Договір «{value}» укладено з іншим контрагентом"),
    )
    .auto_fill()
}

/// The columns of the act: the hryvnia ones always, the currency ones of an act in the contract
/// currency.
pub const DATE: ColumnKey<NaiveDate> = ColumnKey::flow("date");
pub const DOCUMENT: ColumnKey<String> = ColumnKey::flow("document");
pub const DEBIT: ColumnKey<Amount> = ColumnKey::flow("debit");
pub const CREDIT: ColumnKey<Amount> = ColumnKey::flow("credit");
pub const CUR_DEBIT: ColumnKey<Amount> = ColumnKey::flow("curDebit");
pub const CUR_CREDIT: ColumnKey<Amount> = ColumnKey::flow("curCredit");

/// The totals of the act (`result.totals`): the turnovers and the balances in hryvnias and, for an
/// act in the contract currency, in that currency. The print form reads them back.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ActTotals {
    pub debit: Amount,
    pub credit: Amount,
    pub opening_balance: Amount,
    pub closing_balance: Amount,
    pub cur: Option<ActCurTotals>,
}

/// The totals of an act in the contract currency.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActCurTotals {
    pub debit: CurAmount,
    pub credit: CurAmount,
    pub opening_balance: CurAmount,
    pub closing_balance: CurAmount,
}

/// The cells of [`ActTotals`] in `result.totals`, as numbers: an act in a foreign currency names
/// the currency in its subtitle and columns (`curDebit` is «Дебет, USD»).
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TotalsCells {
    debit: Amount,
    credit: Amount,
    opening_balance: Amount,
    closing_balance: Amount,
    #[serde(flatten)]
    in_currency: Option<CurrencyCells>,
}

/// The cells of [`ActCurTotals`].
#[derive(Serialize, Deserialize)]
struct CurrencyCells {
    #[serde(rename = "curDebit")]
    debit: Amount,
    #[serde(rename = "curCredit")]
    credit: Amount,
    #[serde(rename = "curOpeningBalance")]
    opening_balance: Amount,
    #[serde(rename = "curClosingBalance")]
    closing_balance: Amount,
}

impl ActTotals {
    /// The totals taken from a result of the report (zero when it has none), for an act in
    /// `currency` (none for a hryvnia act). Damaged totals are an error: an act must not print
    /// zeroes instead of them.
    pub fn of(result: &ReportResult, currency: Option<Currency>) -> Result<Self> {
        let cells = if result.totals.is_empty() {
            TotalsCells::default()
        } else {
            serde_json::from_value(Value::Object(result.totals.clone()))
                .map_err(|e| Error::internal(format!("підсумки акта звірки: {e}")))?
        };
        let cur = match (currency, cells.in_currency) {
            (Some(c), Some(t)) => Some(ActCurTotals {
                debit: CurAmount::new(t.debit, c),
                credit: CurAmount::new(t.credit, c),
                opening_balance: CurAmount::new(t.opening_balance, c),
                closing_balance: CurAmount::new(t.closing_balance, c),
            }),
            _ => None,
        };
        Ok(ActTotals {
            debit: cells.debit,
            credit: cells.credit,
            opening_balance: cells.opening_balance,
            closing_balance: cells.closing_balance,
            cur,
        })
    }

    fn put(&self, result: &mut ReportResult) -> Result<()> {
        let cells = TotalsCells {
            debit: self.debit,
            credit: self.credit,
            opening_balance: self.opening_balance,
            closing_balance: self.closing_balance,
            in_currency: self.cur.map(|t| CurrencyCells {
                debit: t.debit.amount(),
                credit: t.credit.amount(),
                opening_balance: t.opening_balance.amount(),
                closing_balance: t.closing_balance.amount(),
            }),
        };
        if let Value::Object(cells) = serde_json::to_value(cells)
            .map_err(|e| Error::internal(format!("підсумки акта звірки: {e}")))?
        {
            result.totals.extend(cells);
        }
        Ok(())
    }
}

/// Debit/credit of a settlements movement in the act.
pub fn act_side(side: Side, sign: i8, amount: Amount) -> (Amount, Amount) {
    let increases_their_debt = match side {
        Side::Customer => sign > 0,
        Side::Supplier => sign <= 0,
    };
    if increases_their_debt {
        (amount, Amount::ZERO)
    } else {
        (Amount::ZERO, amount)
    }
}

/// The net balance of `settlements` in hryvnias and in the currency of the contracts: the
/// customer side minus the supplier side.
fn net_balance(
    ctx: &ReadCtx<'_>,
    org: &Id,
    at: MomentBound,
    filter: &DimFilter,
) -> Result<(Amount, Amount)> {
    let mut net = (Amount::ZERO, Amount::ZERO);
    for r in ctx.balance_of::<SettlementRecord>(org, at, filter)? {
        let (a, c) = match r.side {
            Side::Customer => (r.amount, r.cur_amount.amount()),
            Side::Supplier => (-r.amount, -r.cur_amount.amount()),
        };
        net.0 += a;
        net.1 += c;
    }
    Ok(net)
}

/// Whether 685 under `contract` holds a buyer's overpayment demanded back in money. This is so for
/// a sale contract (`SALE_CONTRACTS`) in a foreign currency, the only kind of contract under which
/// «Вимога про повернення переплати» moves it there. The answer is kept in `known` for the duration
/// of the call.
///
/// `contract` is the stored second analytics of `account` (685 or its sub-account). The kind
/// «Договори» holds an item of its catalog (`engine.subconto_matches_kind`), so a text that is no
/// id, or an id of no item, means a damaged database. It is an error that names the analytics and
/// the account, not «no contract», which would silently leave the line out of the act.
fn demanded_contract(
    ctx: &ReadCtx<'_>,
    account: &str,
    contract: &str,
    known: &mut std::collections::BTreeMap<String, bool>,
) -> Result<bool> {
    if let Some(v) = known.get(contract) {
        return Ok(*v);
    }
    // A text that is not an id means a damaged database; the error names the analytics of the
    // account.
    let v = match module_sdk_ledger::stored_subconto(
        ctx.app(),
        Contract::CODE,
        Some(account),
        Some(contract),
    )? {
        Some(id) => {
            let item = ctx.catalog_item_opt(&id)?.ok_or_else(|| {
                Error::internal(format!(
                    "у збережених облікових даних договір рахунку {account} посилається на «{id}», якого в базі немає. Перевірте базу або відновіть її з резервної копії"
                ))
            })?;
            // A contract without a kind is not a sale contract.
            let kind = item.data.read(ContractData::F.kind)?;
            kind.is_some_and(|k| {
                module_sdk_ledger::settlements::SALE_CONTRACTS.contains(&k.as_str())
            }) && module_sdk_ledger::fx::contract_currency_of(ctx, &id)?.is_foreign()
        }
        // The callers' `let Some(c)` has already filtered out a blank contract.
        None => false,
    };
    known.insert(contract.to_string(), v);
    Ok(v)
}

/// The balance at `at` of the overpayments demanded back on 685, per counterparty (its id): net Дт
/// − Кт in hryvnias and in the currency of the contracts (a credit means we owe the buyer),
/// narrowed to a counterparty and a contract when given.
pub fn demanded_balances(
    ctx: &ReadCtx<'_>,
    org: &Id,
    at: MomentBound,
    counterparty: Option<&Ref<Counterparty>>,
    contract: Option<&Ref<Contract>>,
) -> Result<std::collections::BTreeMap<String, (Amount, Amount)>> {
    let mut q = AccountQuery::new(module_sdk_ledger::acc::OTHER_CREDITORS.code())
        .by_subconto(2)
        .by_currency();
    if let Some(cp) = counterparty {
        q = q.sub(0, cp);
    }
    if let Some(c) = contract {
        q = q.sub(1, c);
    }
    let mut known = std::collections::BTreeMap::new();
    let mut out: std::collections::BTreeMap<String, (Amount, Amount)> = Default::default();
    for row in ctx.account_balance(org, &q, at)? {
        let (Some(cp), Some(c)) = (row.sub[0].clone(), row.sub[1].clone()) else {
            continue;
        };
        if !demanded_contract(ctx, &row.account, &c, &mut known)? {
            continue;
        }
        let e = out.entry(cp).or_default();
        e.0 += row.net();
        e.1 += match row.cur() {
            Some(c) => c.amount(),
            // A row without the currency: hryvnias only.
            None => Amount::ZERO,
        };
    }
    Ok(out)
}

/// A line of the act: a movement of `settlements` or an entry of 685 of a demanded overpayment.
struct Line {
    moment: Moment,
    /// Sort key in the act: 0 for the register, 1 for 685, then the id of the row.
    order: (u8, i64),
    recorder: Id,
    debit: Amount,
    credit: Amount,
    /// Debit and credit in the currency of an act in a foreign currency (none in hryvnias).
    cur: Option<(CurAmount, CurAmount)>,
    /// Дт − Кт in units of the contract currency (an exchange difference has none). A document with
    /// both register movements and 685 entries that nets to zero in hryvnias and in these units is
    /// left out of the act.
    units_net: Amount,
}

/// The 685 entries of the overpayments demanded back, for the counterparty (and the contract) of an
/// act in its period, from our side: Кт 685 means we owe the buyer more (credit), Дт 685 means our
/// refund or a smaller debt after an exchange difference (debit).
fn demanded_lines(ctx: &ReadCtx<'_>, scope: &ActScope) -> Result<Vec<Line>> {
    let cp = scope.counterparty.id().to_string();
    let mut key = SubcontoKey::new(module_sdk_ledger::acc::OTHER_CREDITORS.code(), &cp);
    let contract = scope.contract.map(|c| c.id().to_string());
    if let Some(c) = &contract {
        key = key.sub2(c);
    }
    let period = (
        MomentBound::start_of_day(scope.from),
        MomentBound::end_of_day(scope.to),
    );
    let mut known = std::collections::BTreeMap::new();
    let mut out = Vec::new();
    for e in ctx.key_entries(&scope.org, &key, Some(scope.from), Some(scope.to))? {
        if period.0.includes(e.moment) || !period.1.includes(e.moment) {
            continue;
        }
        // An exchange difference has no amount in the currency.
        let cur_of = |c: &Option<module_sdk_ledger::kernel::CurAmount>| match c {
            Some(c) => c.amount(),
            None => Amount::ZERO,
        };
        for (account, subs, debit) in [
            (&e.entry.dr, &e.entry.dr_sub, true),
            (&e.entry.cr, &e.entry.cr_sub, false),
        ] {
            if !module_sdk_ledger::acc::OTHER_CREDITORS.covers(account)
                || subs[0].as_deref() != Some(cp.as_str())
            {
                continue;
            }
            let Some(c) = subs[1].as_deref() else {
                continue;
            };
            if contract.as_deref().is_some_and(|f| f != c)
                || !demanded_contract(ctx, account, c, &mut known)?
            {
                continue;
            }
            let (amount, cur) = if debit {
                (e.entry.amount, cur_of(&e.entry.dr_cur))
            } else {
                (e.entry.amount, cur_of(&e.entry.cr_cur))
            };
            let (cur_debit, cur_credit) = if debit {
                (cur, Amount::ZERO)
            } else {
                (Amount::ZERO, cur)
            };
            out.push(Line {
                moment: e.moment,
                order: (1, e.id),
                recorder: e.recorder_id,
                debit: if debit { amount } else { Amount::ZERO },
                credit: if debit { Amount::ZERO } else { amount },
                cur: scope
                    .currency
                    .map(|c| (CurAmount::new(cur_debit, c), CurAmount::new(cur_credit, c))),
                units_net: cur_debit - cur_credit,
            });
        }
    }
    Ok(out)
}

/// The lines of an act in order: the movements of `settlements` and the 685 entries of the demanded
/// overpayments. A document with both that nets to nothing in hryvnias and in the currency is left
/// out: that is «Вимога про повернення переплати», which moves the debt to the buyer from 681 to
/// 685.
fn act_lines(ctx: &ReadCtx<'_>, scope: &ActScope) -> Result<Vec<Line>> {
    let mut lines: Vec<Line> = scope
        .movements
        .iter()
        .map(|(m, r)| {
            let (debit, credit) = act_side(r.side, m.sign, r.amount);
            // All settlements of an act in a foreign currency are in that currency
            // ([`act_currency`]).
            let (cur_debit, cur_credit) = act_side(r.side, m.sign, r.cur_amount.amount());
            Line {
                moment: m.moment,
                order: (0, m.id),
                recorder: m.recorder_id,
                debit,
                credit,
                cur: scope
                    .currency
                    .map(|c| (CurAmount::new(cur_debit, c), CurAmount::new(cur_credit, c))),
                units_net: cur_debit - cur_credit,
            }
        })
        .collect();
    let demanded = demanded_lines(ctx, scope)?;
    if !demanded.is_empty() {
        // Per document: (register, 685, net hryvnias, net currency).
        let mut net: std::collections::BTreeMap<Id, (bool, bool, Amount, Amount)> =
            Default::default();
        for l in lines.iter().chain(demanded.iter()) {
            let e = net.entry(l.recorder).or_default();
            if l.order.0 == 0 {
                e.0 = true;
            } else {
                e.1 = true;
            }
            e.2 += l.debit - l.credit;
            e.3 += l.units_net;
        }
        lines.extend(demanded);
        lines.retain(|l| {
            !net.get(&l.recorder)
                .is_some_and(|(reg, acc, uah, cur)| *reg && *acc && uah.is_zero() && cur.is_zero())
        });
        lines.sort_by_key(|l| (l.moment, l.order));
    }
    Ok(lines)
}

/// What an act covers: the counterparty, the contract (blank for all of its contracts), the period
/// and the movements of `settlements` in it, with the currency of the act. The report and its print
/// form read the same scope.
pub struct ActScope {
    pub org: Id,
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub counterparty: Ref<Counterparty>,
    pub contract: Option<Ref<Contract>>,
    pub filter: DimFilter,
    pub movements: Vec<(StoredMovement, SettlementRecord)>,
    /// The single foreign currency of the act's settlements ([`act_currency`]).
    pub currency: Option<Currency>,
}

impl ActScope {
    /// The scope given by the report parameters.
    pub fn of(ctx: &ReadCtx<'_>, params: &Value) -> Result<Self> {
        let p: ActParams = read(params)?;
        let org = p.period.org();
        let (from, to) = p.period.range()?;
        let (counterparty, contract) = (p.counterparty, p.contract);
        let filter = DimFilter::new()
            .dim(SettlementRecord::F.counterparty, &counterparty)
            .dim_opt(SettlementRecord::F.contract, contract.as_ref());
        let mut movements = ctx.movements_of::<SettlementRecord>(
            MovementQuery::new(SettlementRecord::CODE, org)
                .filter(filter.clone())
                .after(MomentBound::start_of_day(from))
                .through(MomentBound::end_of_day(to)),
        )?;
        movements.sort_by_key(|(m, _)| (m.moment, m.id));
        let currency = act_currency(ctx, &org, &filter, contract, from, to, &movements)?;
        Ok(ActScope {
            org,
            from,
            to,
            counterparty,
            contract,
            filter,
            movements,
            currency,
        })
    }
}

/// The single foreign currency of an act's settlements: that of the contract, or of every contract
/// with a balance at the start or end of the period or a movement in it. `None` for hryvnia or
/// several currencies (the act is then in hryvnias only).
pub fn act_currency(
    ctx: &ReadCtx<'_>,
    org: &Id,
    filter: &DimFilter,
    contract: Option<Ref<Contract>>,
    from: NaiveDate,
    to: NaiveDate,
    movements: &[(StoredMovement, SettlementRecord)],
) -> Result<Option<Currency>> {
    if let Some(c) = contract {
        let cur = module_sdk_ledger::fx::contract_currency_of(ctx, &c.id())?;
        return Ok(cur.is_foreign().then_some(cur));
    }
    let mut contracts: BTreeSet<Option<Id>> = BTreeSet::new();
    for at in [MomentBound::start_of_day(from), MomentBound::end_of_day(to)] {
        for r in ctx.balance_of::<SettlementRecord>(org, at, filter)? {
            if !r.amount.is_zero() || !r.cur_amount.is_zero() {
                contracts.insert(r.contract.map(|c| c.id()));
            }
        }
    }
    for (_, r) in movements {
        contracts.insert(r.contract.map(|c| c.id()));
    }
    let mut currencies = BTreeSet::new();
    for c in contracts {
        let cur = match c {
            Some(id) => module_sdk_ledger::fx::contract_currency_of(ctx, &id)?,
            None => Currency::UAH,
        };
        currencies.insert(cur);
    }
    Ok(match currencies.len() {
        1 => currencies.into_iter().next().filter(|c| c.is_foreign()),
        _ => None,
    })
}

/// A balance row: a positive balance goes on the debit side, a negative one on the credit side, and
/// a closed one shows as «0,00» on the debit side, not blank.
fn balance_row(label: &str, balance: Amount, cur: Option<CurAmount>) -> ReportRow {
    let row = ReportRow::new(0)
        .style(RowStyle::Total)
        .put(&DOCUMENT, &label.to_string())
        .net_balance(DEBIT.key(), CREDIT.key(), balance);
    match cur {
        Some(c) => row.net_balance(CUR_DEBIT.key(), CUR_CREDIT.key(), c.amount()),
        None => row,
    }
}

impl Report for ReconciliationAct {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(RECONCILIATION_ACT, "Акт звірки взаєморозрахунків")
            .keywords(&["акт звірки", "оплати контрагента", "взаєморозрахунки"])
            .params(ActParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let scope = ActScope::of(ctx, params)?;
        let currency = scope.currency;
        let opening = balance_at(ctx, &scope, MomentBound::start_of_day(scope.from))?;
        let closing = balance_at(ctx, &scope, MomentBound::end_of_day(scope.to))?;
        let (subtitle, columns) = heading(ctx, &scope);
        let mut result = ReportResult::new("Акт звірки взаєморозрахунків", subtitle, columns);
        result.rows.push(balance_row(
            "Сальдо на початок періоду",
            opening.uah,
            opening.cur,
        ));
        let (mut debit, mut credit) = (Amount::ZERO, Amount::ZERO);
        let mut in_currency = currency.map(|c| (CurAmount::zero(c), CurAmount::zero(c)));
        for l in act_lines(ctx, &scope)? {
            debit += l.debit;
            credit += l.credit;
            if let (Some((cur_debit, cur_credit)), Some((cdr, ccr))) = (in_currency.as_mut(), l.cur)
            {
                *cur_debit = cur_debit.checked_add(cdr)?;
                *cur_credit = cur_credit.checked_add(ccr)?;
            }
            result.rows.push(line_row(ctx, &l, currency.is_some())?);
        }
        let mut turnover = ReportRow::new(0)
            .style(RowStyle::Total)
            .put(&DOCUMENT, &"Обороти за період".to_string())
            .put(&DEBIT, &debit)
            .put(&CREDIT, &credit);
        if let Some((cur_debit, cur_credit)) = in_currency {
            turnover = turnover
                .put(&CUR_DEBIT, &cur_debit.amount())
                .put(&CUR_CREDIT, &cur_credit.amount());
        }
        result.rows.push(turnover);
        result.rows.push(balance_row(
            "Сальдо на кінець періоду",
            closing.uah,
            closing.cur,
        ));
        ActTotals {
            debit,
            credit,
            opening_balance: opening.uah,
            closing_balance: closing.uah,
            cur: match (in_currency, opening.cur, closing.cur) {
                (Some((debit, credit)), Some(opening_balance), Some(closing_balance)) => {
                    Some(ActCurTotals {
                        debit,
                        credit,
                        opening_balance,
                        closing_balance,
                    })
                }
                _ => None,
            },
        }
        .put(&mut result)?;
        result.notices(outside_the_act(ctx, &scope)?);
        Ok(result)
    }
}

/// The balances of 374, 375, 377 and 685 with the counterparty that the act does not show (it is
/// built from the settlements of sales and purchases): rent, claims, a loan. Without this line an
/// act of 0,00 reads as «no debts».
fn outside_the_act(ctx: &ReadCtx<'_>, scope: &ActScope) -> Result<Option<Notice>> {
    let at = MomentBound::end_of_day(scope.to);
    let mut left: std::collections::BTreeMap<String, Amount> = Default::default();
    let chart = ctx.chart()?;

    for group in OUTSIDE {
        if chart.get(group).is_none() {
            continue;
        }
        for row in ctx.account_balance(&scope.org, &AccountQuery::new(group).by_subconto(3), at)? {
            let sub = |kind: &str| {
                chart
                    .get(&row.account)
                    .and_then(|a| a.subconto_index(kind))
                    .and_then(|i| row.sub[i].clone())
            };
            let of_scope = sub("counterparty") == Some(scope.counterparty.id().to_string())
                && scope
                    .contract
                    .is_none_or(|c| sub("contract") == Some(c.id().to_string()));
            if of_scope {
                *left.entry(row.account.clone()).or_default() += row.net();
            }
        }
    }

    let demanded = demanded_balances(
        ctx,
        &scope.org,
        at,
        Some(&scope.counterparty),
        scope.contract.as_ref(),
    )?;
    if let Some((uah, _)) = demanded.get(&scope.counterparty.id().to_string()) {
        *left
            .entry(module_sdk_ledger::acc::OTHER_CREDITORS.code().to_string())
            .or_default() -= *uah;
    }

    left.retain(|_, v| !v.is_zero());
    if left.is_empty() {
        return Ok(None);
    }

    let listed: Vec<String> = left
        .iter()
        .map(|(account, v)| {
            let side = if v.is_negative() { "Кт" } else { "Дт" };
            format!(
                "{account} — {side} {}",
                module_sdk_ledger::format::money(v.abs())
            )
        })
        .collect();
    Ok(Some(Notice::new(
        TradeNotice::ActOutsideBalance,
        format!(
            "В акті немає сальдо інших розрахунків із контрагентом на {}: {}. Акт показує розрахунки за продажем і закупівлею (рахунки 36, 63, 681, 371); решту дивіться у звіті «Картка рахунку»",
            module_sdk_ledger::kernel::format_date_ua(scope.to),
            listed.join(", ")
        ),
    )))
}

/// The balance of the act at a moment.
struct ActBalance {
    uah: Amount,
    /// In the currency of the act.
    cur: Option<CurAmount>,
}

/// The balance of the scope at `at`, with the overpayments demanded back from the counterparty.
fn balance_at(ctx: &ReadCtx<'_>, scope: &ActScope, at: MomentBound) -> Result<ActBalance> {
    let (uah, cur) = net_balance(ctx, &scope.org, at, &scope.filter)?;
    let demanded = demanded_balances(
        ctx,
        &scope.org,
        at,
        Some(&scope.counterparty),
        scope.contract.as_ref(),
    )?;
    let (demanded_uah, demanded_cur) = match demanded.get(&scope.counterparty.id().to_string()) {
        Some(v) => *v,
        // No overpayment is demanded back for this counterparty.
        None => (Amount::ZERO, Amount::ZERO),
    };
    Ok(ActBalance {
        uah: uah + demanded_uah,
        cur: scope
            .currency
            .map(|c| CurAmount::new(cur + demanded_cur, c)),
    })
}

/// The subtitle and the columns: an act in a foreign currency has both the hryvnia and the currency
/// ones.
fn heading(ctx: &ReadCtx<'_>, scope: &ActScope) -> (String, Vec<Column>) {
    let names = ctx.names();
    let mut subtitle = format!(
        "{}, {}",
        names.get(&scope.counterparty.id().to_string()),
        period_subtitle(scope.from, scope.to)
    );
    if let Some(c) = scope.contract {
        subtitle.push_str(&format!(", {}", names.get(&c.id().to_string())));
    }

    let mut columns = vec![DATE.column("Дата"), DOCUMENT.column("Документ")];
    if let Some(cur) = scope.currency {
        subtitle.push_str(&format!(", у валюті договору {cur} і в гривні"));
        columns.extend([
            DEBIT.column("Дебет, грн"),
            CREDIT.column("Кредит, грн"),
            CUR_DEBIT.column(&format!("Дебет, {cur}")),
            CUR_CREDIT.column(&format!("Кредит, {cur}")),
        ]);
    } else {
        columns.extend([DEBIT.column("Дебет"), CREDIT.column("Кредит")]);
    }
    (subtitle, columns)
}

/// The row of a line of the act; `in_currency`: the act has the currency columns.
fn line_row(ctx: &ReadCtx<'_>, l: &Line, in_currency: bool) -> Result<ReportRow> {
    let title = ctx
        .document_title(&l.recorder)?
        .unwrap_or_else(|| l.recorder.to_string());
    let mut row = ReportRow::new(0)
        .put(&DATE, &l.moment.date)
        .put(&DOCUMENT, &title)
        .put(&DEBIT, &l.debit)
        .put(&CREDIT, &l.credit);
    let (date, dr, cr) = (DATE, DEBIT, CREDIT);
    let (cur_dr, cur_cr) = (CUR_DEBIT, CUR_CREDIT);
    let mut drilled = vec![date.key(), dr.key(), cr.key()];
    if in_currency && let Some((debit, credit)) = l.cur {
        row = row
            .put(&cur_dr, &debit.amount())
            .put(&cur_cr, &credit.amount());
        drilled.extend([cur_dr.key(), cur_cr.key()]);
    }
    Ok(row.drill_row(DOCUMENT.key(), &drilled, &Drill::document(l.recorder)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use module_sdk_ledger::testing::amount;

    /// The act prints the totals of the report: none are zero, damaged ones are refused.
    #[test]
    fn damaged_totals_are_an_error() {
        let mut result = ReportResult::new("Акт звірки взаєморозрахунків", "", Vec::new());
        assert_eq!(ActTotals::of(&result, None).unwrap(), ActTotals::default());
        result.totals.put(DEBIT.key(), amount("10"));
        assert!(ActTotals::of(&result, None).is_err());
    }

    #[test]
    fn sides_of_the_act() {
        let a = amount("10");
        assert_eq!(act_side(Side::Customer, 1, a), (a, Amount::ZERO)); // our shipment
        assert_eq!(act_side(Side::Customer, -1, a), (Amount::ZERO, a)); // their payment
        assert_eq!(act_side(Side::Supplier, 1, a), (Amount::ZERO, a)); // their delivery
        assert_eq!(act_side(Side::Supplier, -1, a), (a, Amount::ZERO)); // our payment
    }
}
