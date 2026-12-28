//! The reads of the entries: balances, turnovers and lists.

use rusqlite::OptionalExtension;

use super::*;

/// Splits a net balance (debit − credit) into its debit and credit sides. The trial balance
/// ([`ReadCtx::account_balance`]) and the report builder (`gl.balances`) share this rule.
///
/// The rule is the same for every kind of account: a positive net is a debit balance, a negative
/// one a credit balance. The kind decides *where* it is applied: an active-passive account is split
/// per full detail key (subconto and currency), so a debtor and a creditor of one account stay on
/// different sides and assets and liabilities are not offset (НП(С)БО 1, розд. IV, п. 3, абз. 2);
/// an active or passive account is split once per reported row.
///
/// ```
/// use engine::gl::split_balance;
/// use engine::AccountKind;
/// use kernel::Amount;
/// assert_eq!(split_balance(AccountKind::ActivePassive, Amount::from_int(-400)), (Amount::ZERO, Amount::from_int(400)));
/// assert_eq!(split_balance(AccountKind::Active, Amount::from_int(5)), (Amount::from_int(5), Amount::ZERO));
/// ```
pub fn split_balance(kind: AccountKind, net: Amount) -> (Amount, Amount) {
    match kind {
        AccountKind::ActivePassive if net.is_positive() => (net, Amount::ZERO),
        AccountKind::ActivePassive => (Amount::ZERO, -net),
        AccountKind::Active | AccountKind::Passive if net.is_negative() => (Amount::ZERO, -net),
        AccountKind::Active | AccountKind::Passive => (net, Amount::ZERO),
    }
}

/// [`split_balance`] on scaled integers (kopecks).
pub(crate) fn split_scaled(kind: AccountKind, net: i64) -> (i64, i64) {
    let (d, c) = split_balance(kind, Amount::from_scaled(net));
    (d.to_scaled(), c.to_scaled())
}

#[derive(Debug, Clone)]
struct DetailRow {
    account: String,
    sub: [Option<String>; 3],
    currency: Option<String>,
    amount: i64,
    qty: i64,
    cur: i64,
}

pub(crate) fn codes_under(chart: &Chart, account: &str) -> Result<Vec<String>> {
    chart.require(account)?;
    Ok(chart
        .subtree(account)
        .into_iter()
        .map(|a| a.code.clone())
        .collect())
}

/// `source IN (…)` / `source NOT IN (…)` conditions.
pub(in crate::platform::ledger) fn source_conds(
    p: &mut SqlParams,
    conds: &mut Vec<String>,
    include: &[String],
    exclude: &[String],
) {
    if !include.is_empty() {
        let phs: Vec<String> = include.iter().map(|s| p.push(s.clone())).collect();
        conds.push(format!("source IN ({})", phs.join(",")));
    }
    if !exclude.is_empty() {
        let phs: Vec<String> = exclude.iter().map(|s| p.push(s.clone())).collect();
        conds.push(format!("source NOT IN ({})", phs.join(",")));
    }
}

pub(crate) type GroupKey = (String, [Option<String>; 3], Option<String>);

pub(super) type Subs = [Option<String>; 3];
/// Grouping key of `corr_turnovers_by_subconto`: account, subconto, corr account, its
/// subconto, source, period, recorder.
type CorrKey = (
    String,
    Subs,
    String,
    Subs,
    Option<MovementSource>,
    Option<NaiveDate>,
    Option<Id>,
    (Option<Id>, CarriedDims),
);
/// A row of its SQL query: the key columns and the summed amount.
type CorrSqlRow = (
    String,
    Subs,
    String,
    Subs,
    MovementSource,
    Option<NaiveDate>,
    Option<Id>,
    (Option<Id>, Option<DimSetKey>),
    i64,
);

fn group_key(
    account: &str,
    sub: &[Option<String>; 3],
    currency: &Option<String>,
    levels: usize,
    by_currency: bool,
) -> GroupKey {
    let mut s: [Option<String>; 3] = Default::default();
    for (i, v) in sub.iter().enumerate().take(levels) {
        s[i] = v.clone();
    }
    (
        account.to_string(),
        s,
        if by_currency { currency.clone() } else { None },
    )
}

/// Balance rows of a query, built from the net (amount, quantity, currency amount) of every full
/// detail key (account, subconto, currency) at the bound. They are grouped by the query's subconto
/// levels and currency, and active-passive accounts are expanded by the full detail
/// ([`ReadCtx::account_balance`]; the month-end balances of a check,
/// `platform::integrity::month_end`, group the same way).
pub(crate) fn balance_rows(
    detail: BTreeMap<GroupKey, (i64, i64, i64)>,
    q: &AccountQuery,
    chart: &Chart,
) -> Result<Vec<AccBalanceRow>> {
    let mut groups: BTreeMap<GroupKey, BalanceSums> = BTreeMap::new();
    for ((account, sub, currency), net) in detail {
        let key = group_key(
            &account,
            &sub,
            &currency,
            q.group_by_subconto,
            q.by_currency,
        );
        groups
            .entry(key)
            .or_default()
            .add(chart.kind_of(&account)?, net);
    }

    rows_of_groups(groups, chart)
}

/// The sums (scaled) of one row of balances while the full detail is added up.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct BalanceSums {
    /// The debit and the credit of an active-passive account, split per detail key.
    expanded: (i64, i64),
    pub(super) net: i64,
    pub(super) qty: i64,
    pub(super) in_currency: i64,
}

impl BalanceSums {
    /// Adds the net (amount, quantity, currency amount) of one full detail key.
    fn add(&mut self, kind: AccountKind, (net, qty, in_currency): (i64, i64, i64)) {
        if kind == AccountKind::ActivePassive {
            let (dr, cr) = split_scaled(kind, net);
            self.expanded.0 += dr;
            self.expanded.1 += cr;
        }
        self.net += net;
        self.qty += qty;
        self.in_currency += in_currency;
    }

    /// The balance `(debit, credit)` of the row: an active or passive account is split once.
    pub(super) fn sides(&self, kind: AccountKind) -> (i64, i64) {
        match kind {
            AccountKind::ActivePassive => self.expanded,
            AccountKind::Active | AccountKind::Passive => split_scaled(kind, self.net),
        }
    }
}

/// The rows of the groups of balances, without the empty ones.
pub(super) fn rows_of_groups(
    groups: BTreeMap<GroupKey, BalanceSums>,
    chart: &Chart,
) -> Result<Vec<AccBalanceRow>> {
    let mut out = Vec::new();
    for ((account, sub, currency), sums) in groups {
        let (dr, cr) = sums.sides(chart.kind_of(&account)?);
        if [dr, cr, sums.qty, sums.in_currency].iter().all(|v| *v == 0) {
            continue;
        }

        let in_currency = amount_in_currency(currency.as_deref(), sums.in_currency)?;
        out.push(AccBalanceRow {
            account,
            sub,
            currency,
            dr: Amount::from_scaled(dr),
            cr: Amount::from_scaled(cr),
            qty: Qty::from_scaled(sums.qty),
            in_currency,
        });
    }
    Ok(out)
}

/// The balance rows of a query from the debit and the credit detail rows through the bound:
/// the net per full detail key, then [`balance_rows`].
fn balance_of_detail(
    dr: Vec<DetailRow>,
    cr: Vec<DetailRow>,
    q: &AccountQuery,
    chart: &Chart,
) -> Result<Vec<AccBalanceRow>> {
    // Net per full detail key.
    let mut detail: BTreeMap<GroupKey, (i64, i64, i64)> = BTreeMap::new();
    for r in dr {
        let e = detail.entry((r.account, r.sub, r.currency)).or_default();
        e.0 += r.amount;
        e.1 += r.qty;
        e.2 += r.cur;
    }
    for r in cr {
        let e = detail.entry((r.account, r.sub, r.currency)).or_default();
        e.0 -= r.amount;
        e.1 -= r.qty;
        e.2 -= r.cur;
    }
    balance_rows(detail, q, chart)
}

/// The sums (scaled) of one row of turnovers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct TurnoverSums {
    pub(super) dr: i64,
    pub(super) cr: i64,
    pub(super) qty_dr: i64,
    pub(super) qty_cr: i64,
    pub(super) dr_in_currency: i64,
    cr_in_currency: i64,
}

impl TurnoverSums {
    fn add_debit(&mut self, r: &DetailRow) {
        self.dr += r.amount;
        self.qty_dr += r.qty;
        self.dr_in_currency += r.cur;
    }

    fn add_credit(&mut self, r: &DetailRow) {
        self.cr += r.amount;
        self.qty_cr += r.qty;
        self.cr_in_currency += r.cur;
    }

    fn add(&mut self, other: &TurnoverSums) {
        self.dr += other.dr;
        self.cr += other.cr;
        self.qty_dr += other.qty_dr;
        self.qty_cr += other.qty_cr;
        self.dr_in_currency += other.dr_in_currency;
        self.cr_in_currency += other.cr_in_currency;
    }

    pub(super) fn is_empty(&self) -> bool {
        *self == TurnoverSums::default()
    }
}

/// The rows of the groups of turnovers.
pub(super) fn turnover_rows(
    groups: BTreeMap<GroupKey, TurnoverSums>,
) -> Result<Vec<AccTurnoverRow>> {
    groups
        .into_iter()
        .map(|((account, sub, currency), sums)| {
            let in_currency = |scaled| amount_in_currency(currency.as_deref(), scaled);
            Ok(AccTurnoverRow {
                debit_in_currency: in_currency(sums.dr_in_currency)?,
                credit_in_currency: in_currency(sums.cr_in_currency)?,
                account,
                sub,
                currency,
                dr: Amount::from_scaled(sums.dr),
                cr: Amount::from_scaled(sums.cr),
                qty_dr: Qty::from_scaled(sums.qty_dr),
                qty_cr: Qty::from_scaled(sums.qty_cr),
            })
        })
        .collect()
}

/// Whose entries [`ReadCtx::gl_detail`] reads.
#[derive(Debug, Clone, Copy)]
enum Recorders<'r> {
    All,
    /// Every recorder except this one (a document being posted reads its balances without its own
    /// entries).
    Without(&'r Id),
    /// Only this recorder, by its index (the part of the folds that `Without` leaves out).
    Only(&'r Id),
}

impl<'r> Recorders<'r> {
    fn without(exclude: Option<&'r Id>) -> Self {
        match exclude {
            Some(r) => Recorders::Without(r),
            None => Recorders::All,
        }
    }
}

/// The net amount and quantity of the accounts at the end of the month, from the folds: the
/// balance «now» less the later months. `sub1` narrows them to one first subconto.
fn nets_of_months(
    folds: &Folds<'_>,
    org: &Id,
    codes: &[String],
    sub1: Option<&String>,
    month: kernel::Period,
) -> Result<Vec<DetailRow>> {
    // Account → [net amount, net qty].
    let mut nets: BTreeMap<String, [i64; 2]> = BTreeMap::new();
    let mut read = |sql: &str, sign: i64| -> Result<()> {
        let mut p = SqlParams::new();
        let o = p.push(*org);
        let m = p.push(month.to_string());
        let list = p.push_list(codes.iter().cloned());
        let mut text = sql
            .replace("{o}", &o)
            .replace("{m}", &m)
            .replace("{codes}", &list);
        if let Some(v) = sub1 {
            let ph = p.push(v.clone());
            text.push_str(&format!(" AND sub1 = {ph}"));
        }
        text.push_str(" GROUP BY account");
        let mut stmt = folds.conn().prepare_cached(&text)?;
        let refs = p.refs();
        let mut rows = stmt.query(refs.as_slice())?;
        while let Some(r) = rows.next()? {
            let slot = nets.entry(r.get(0)?).or_default();
            for (i, v) in slot.iter_mut().enumerate() {
                *v += sign * r.get::<_, i64>(1 + i)?;
            }
        }
        Ok(())
    };
    if sub1.is_some() {
        read(
            "SELECT account, SUM(net_amount), SUM(net_qty) FROM drv_core_gl_detail_balances
              WHERE org_id = {o} AND account IN {codes}",
            1,
        )?;
        read(
            "SELECT account, SUM(dr_amount - cr_amount), SUM(dr_qty - cr_qty)
               FROM drv_core_gl_sub1_totals
              WHERE org_id = {o} AND account IN {codes} AND period > {m}",
            -1,
        )?;
    } else {
        read(
            "SELECT account, SUM(net_amount), SUM(net_qty) FROM drv_core_gl_balances
              WHERE org_id = {o} AND account IN {codes}",
            1,
        )?;
        read(
            "SELECT account, SUM(dr_amount - cr_amount), SUM(dr_qty - cr_qty)
               FROM drv_core_gl_totals
              WHERE org_id = {o} AND account IN {codes} AND period > {m}",
            -1,
        )?;
    }

    Ok(nets
        .into_iter()
        .filter(|(_, [net, qty])| *net != 0 || *qty != 0)
        .map(|(account, [net, qty])| DetailRow {
            account,
            sub: [None, None, None],
            currency: None,
            amount: net,
            qty,
            cur: 0,
        })
        .collect())
}

/// The full detail: the open keys, narrowed by the subconto of the query.
fn open_keys(
    folds: &Folds<'_>,
    org: &Id,
    codes: &[String],
    q: &AccountQuery,
) -> Result<Vec<DetailRow>> {
    let mut p = SqlParams::new();
    let o = p.push(*org);
    let list = p.push_list(codes.iter().cloned());
    let mut text = format!(
        "SELECT account, sub1, sub2, sub3, currency, net_amount, net_qty, net_cur
           FROM drv_core_gl_detail_balances WHERE org_id = {o} AND account IN {list}"
    );
    for (i, f) in q.sub_filter.iter().enumerate() {
        if let Some(v) = f {
            let ph = p.push(v.clone());
            text.push_str(&format!(" AND sub{} = {ph}", sql::int(i + 1)));
        }
    }
    // A part of the key a side lacks is the empty text in the folds, `None` in the entries.
    let part = |v: String| (!v.is_empty()).then_some(v);
    let mut stmt = folds.conn().prepare_cached(&text)?;
    let refs = p.refs();
    let rows = stmt.query_map(refs.as_slice(), |r| {
        Ok(DetailRow {
            account: r.get(0)?,
            sub: [part(r.get(1)?), part(r.get(2)?), part(r.get(3)?)],
            currency: part(r.get(4)?),
            amount: r.get(5)?,
            qty: r.get(6)?,
            cur: r.get(7)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// A row of [`ReadCtx::corr_turnovers_of_entries`] as read.
fn corr_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CorrSqlRow> {
    Ok((
        r.get::<_, String>(0)?,
        [r.get(1)?, r.get(2)?, r.get(3)?],
        r.get::<_, String>(4)?,
        [r.get(5)?, r.get(6)?, r.get(7)?],
        r.get::<_, MovementSource>(8)?,
        r.get::<_, Option<NaiveDate>>(9)?,
        r.get::<_, Option<Id>>(10)?,
        (
            r.get::<_, Option<Id>>(11)?,
            r.get::<_, Option<DimSetKey>>(12)?,
        ),
        r.get::<_, i64>(13)?,
    ))
}

/// The key of the group the row belongs to by the levels of the query, and its sum.
fn corr_key(row: CorrSqlRow, q: &CorrQuery) -> (CorrKey, i64) {
    let (account, sub, corr, corr_sub, source, period, recorder, (carrier, dims), sum) = row;
    let cut = |s: [Option<String>; 3], n: usize| -> [Option<String>; 3] {
        let mut out: [Option<String>; 3] = Default::default();
        for (i, v) in s.into_iter().enumerate().take(n) {
            out[i] = v;
        }
        out
    };
    let key = (
        account,
        cut(sub, q.group_by_subconto),
        corr,
        cut(corr_sub, q.group_by_corr_subconto),
        q.by_source.then_some(source),
        period,
        recorder,
        (carrier, CarriedDims::of(dims)),
    );
    (key, sum)
}

/// The turnovers (debit, credit) by group as rows, without the empty ones.
fn corr_detail_rows(acc: BTreeMap<CorrKey, (i64, i64)>) -> Vec<CorrDetailRow> {
    acc.into_iter()
        .filter(|(_, (d, c))| *d != 0 || *c != 0)
        .map(
            |(
                (account, sub, corr, corr_sub, source, period, recorder, (carrier, dims)),
                (d, c),
            )| {
                CorrDetailRow {
                    account,
                    sub,
                    corr,
                    corr_sub,
                    source,
                    period,
                    recorder,
                    dr: Amount::from_scaled(d),
                    cr: Amount::from_scaled(c),
                    carrier,
                    dims,
                }
            },
        )
        .collect()
}

impl ReadCtx<'_> {
    fn gl_detail(
        &self,
        org: &Id,
        q: &AccountQuery,
        lower: Option<MomentBound>,
        upper: Option<MomentBound>,
        recorders: Recorders<'_>,
        chart: &Chart,
    ) -> Result<(Vec<DetailRow>, Vec<DetailRow>)> {
        // An empty account means "all accounts".
        let codes = if q.account.is_empty() {
            None
        } else {
            Some(codes_under(chart, &q.account)?)
        };
        let rows_of = |side: &str| -> Result<Vec<DetailRow>> {
            let mut p = SqlParams::new();
            let o = p.push(*org);
            let account_cond = match &codes {
                Some(codes) => format!("{side}_account IN {}", p.push_list(codes.iter().cloned())),
                None => format!("{side}_account IS NOT NULL"),
            };
            let mut conds = vec![format!("org_id = {o}"), account_cond];
            if let Some(u) = upper {
                conds.push(p.included(u, ""));
            }
            if let Some(l) = lower {
                conds.push(p.excluded(l, ""));
            }
            for (i, f) in q.sub_filter.iter().enumerate() {
                if let Some(v) = f {
                    let ph = p.push(v.clone());
                    conds.push(format!("{side}_sub{} = {ph}", sql::int(i + 1)));
                }
            }
            // One recorder's entries are read by the recorder index, named explicitly: without
            // `ANALYZE` statistics the planner would pick the account and date index and walk the
            // account's whole history.
            let mut indexed = String::new();
            match recorders {
                Recorders::All => {}
                Recorders::Without(r) => {
                    let ph = p.push(*r);
                    conds.push(format!("recorder_id <> {ph}"));
                }
                Recorders::Only(r) => {
                    let ph = p.push(*r);
                    conds.push(format!("recorder_id = {ph}"));
                    use crate::platform::storage::tables::{GL_ENTRIES, GL_ENTRIES_IX_RECORDER};
                    indexed = crate::platform::sql::indexed_by(&GL_ENTRIES, GL_ENTRIES_IX_RECORDER);
                }
            }
            source_conds(&mut p, &mut conds, &q.sources, &q.exclude_sources);
            let sql = format!(
                "SELECT {side}_account, {side}_sub1, {side}_sub2, {side}_sub3, {side}_currency,
                        SUM(amount), SUM(COALESCE({side}_qty, 0)), SUM(COALESCE({side}_cur_amount, 0))
                 FROM led_core_gl_entries{indexed} WHERE {}
                 GROUP BY {side}_account, {side}_sub1, {side}_sub2, {side}_sub3, {side}_currency",
                conds.join(" AND ")
            );
            let mut stmt = self.conn().prepare_cached(&sql)?;
            let refs = p.refs();
            let rows = stmt.query_map(refs.as_slice(), |r| {
                Ok(DetailRow {
                    account: r.get(0)?,
                    sub: [r.get(1)?, r.get(2)?, r.get(3)?],
                    currency: r.get(4)?,
                    amount: r.get(5)?,
                    qty: r.get(6)?,
                    cur: r.get(7)?,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        Ok((rows_of("dr")?, rows_of("cr")?))
    }

    /// The accounts of `q` if its balance at a moment can be read from the ledger folds
    /// (`totals.rs`; the folds hold every row this connection sees, [`ReadCtx::folds`]): the query
    /// must be for one account (its subtree) and every source (a left-out recorder is subtracted by
    /// its own entries, `account_balance_with`). The folds keep the books' full detail (the
    /// account, the three subconto, the currency: [`crate::platform::ledger::totals::BALANCE_BY_DETAIL`]), so they
    /// serve any grouping, narrowing, account kind and currency. `None` means the rows are read.
    fn totals_fit(&self, q: &AccountQuery, chart: &Chart) -> Result<Option<Vec<String>>> {
        if q.account.is_empty() || !q.sources.is_empty() || !q.exclude_sources.is_empty() {
            return Ok(None);
        }
        codes_under(chart, &q.account).map(Some)
    }

    /// [`ReadCtx::gl_detail`] through `at` from the folds, as net rows (a debit row with a key's
    /// net balance, the rows after `at` reversed; readers take only a key's net): the current
    /// balance of the books less what came after `at`. Both ways read the open keys and what is
    /// after `at`, not the years of the books before it:
    ///
    /// * `net_only` for the account or one object of it (the first subconto, no other narrowing and
    ///   no currency): the net of the whole key, `drv_core_gl_balances` (or the object's rows in
    ///   `drv_core_gl_detail_balances`) less the turnovers of the months after the month of `at`
    ///   (`drv_core_gl_totals` / `drv_core_gl_sub1_totals`, one range of their index) and the
    ///   entries of the month of `at` after it; the rows have only the account;
    /// * otherwise the full detail: every open key of `drv_core_gl_detail_balances` (narrowed by
    ///   the query's subconto) less every entry after `at` (the entry indexes by account and date).
    ///   These are, key by key, the rows the scan would give, so an active-passive account's
    ///   balance expands and a currency account keeps its currency amount exactly as when computed
    ///   from the entries (`balance_rows`).
    fn gl_detail_by_totals(
        &self,
        org: &Id,
        q: &AccountQuery,
        codes: &[String],
        at: MomentBound,
        chart: &Chart,
        net_only: bool,
    ) -> Result<(Vec<DetailRow>, Vec<DetailRow>)> {
        // One transaction for the folds and the entries after `at`.
        let folds = self.folds()?;
        let by_months = net_only && q.sub_filter[1..].iter().all(Option::is_none);
        let month = kernel::Period::of(at.moment().date);
        // The entries after `at`: those of its month (later months come from the folds) or all of
        // them.
        let (later_dr, later_cr) = self.gl_detail(
            org,
            q,
            Some(at),
            by_months.then(|| MomentBound::end_of_day(month.last_day())),
            Recorders::All,
            chart,
        )?;
        // An entry after `at` is taken off the balance: its side changes.
        let (mut dr, cr) = (later_cr, later_dr);
        if by_months {
            dr.extend(nets_of_months(
                &folds,
                org,
                codes,
                q.sub_filter[0].as_ref(),
                month,
            )?);
            return Ok((dr, cr));
        }
        dr.extend(open_keys(&folds, org, codes, q)?);
        Ok((dr, cr))
    }

    /// Account balance at a bound (`account_balance`).
    pub fn account_balance(
        &self,
        org: &Id,
        q: &AccountQuery,
        at: MomentBound,
    ) -> Result<Vec<AccBalanceRow>> {
        // Records what class of data this read depends on, for the verdict, just as a read through
        // the posting context does (the engine or a module calls the method directly;
        // `platform::verdict::capture::of_method`).
        let _read =
            crate::platform::verdict::capture::method(self.capture_key(), "account_balance");
        let chart = self.chart()?;
        self.account_balance_with(org, q, at, None, &chart)
    }

    pub(crate) fn account_balance_with(
        &self,
        org: &Id,
        q: &AccountQuery,
        at: MomentBound,
        exclude_recorder: Option<AnyDocRef>,
        chart: &Chart,
    ) -> Result<Vec<AccBalanceRow>> {
        // Without one recorder (a document being posted reads its balances without itself): the
        // folds less that recorder's entries through `at`. The folds hold every recorder, so a
        // posting does not have to sum the history of its accounts.
        let folds = match self.totals_fit(q, chart)? {
            Some(codes) if self.later_is_shorter(org, &codes, at)? => Some(codes),
            _ => None,
        };
        let (dr, cr) = match folds {
            Some(codes) => {
                let (mut dr, mut cr) =
                    self.gl_detail_by_totals(org, q, &codes, at, chart, false)?;
                if let Some(r) = exclude_recorder {
                    let (own_dr, own_cr) =
                        self.gl_detail(org, q, None, Some(at), Recorders::Only(&r.0), chart)?;
                    cr.extend(own_dr);
                    dr.extend(own_cr);
                }
                (dr, cr)
            }
            None => self.gl_detail(
                org,
                q,
                None,
                Some(at),
                Recorders::without(exclude_recorder.as_ref().map(|r| &r.0)),
                chart,
            )?,
        };
        balance_of_detail(dr, cr, q, chart)
    }

    /// [`ReadCtx::account_balance_with`] computed from every entry, never the folds: the reference
    /// side of the tests «the folds = the scan».
    #[cfg(test)]
    pub(crate) fn account_balance_scan(
        &self,
        org: &Id,
        q: &AccountQuery,
        at: MomentBound,
        exclude_recorder: Option<AnyDocRef>,
        chart: &Chart,
    ) -> Result<Vec<AccBalanceRow>> {
        let recorders = Recorders::without(exclude_recorder.as_ref().map(|r| &r.0));
        let (dr, cr) = self.gl_detail(org, q, None, Some(at), recorders, chart)?;
        balance_of_detail(dr, cr, q, chart)
    }

    /// Whether the books of `codes` after the month of `at` are no longer than those before it,
    /// counted in months with turnovers (the first and last month of each account in
    /// `drv_core_gl_totals`, two index reads per account). If so, the full-detail balance is read
    /// as the current open keys less the entries after `at`, otherwise from the entries up to `at`,
    /// so the shorter side of the moment is read (a balance at the start of the books is not
    /// computed as the open keys less every entry since). A computation chooses this way; the
    /// interactive read ([`ReadCtx::account_balance_by_folds`]) always takes the folds.
    fn later_is_shorter(&self, org: &Id, codes: &[String], at: MomentBound) -> Result<bool> {
        let folds = self.folds()?;
        let month = kernel::Period::of(at.moment().date);
        let parse = |found: String| -> Result<kernel::Period> {
            found
                .parse()
                .map_err(|e| crate::Error::internal(format!("the month `{found}`: {e}")))
        };
        let mut first: Option<kernel::Period> = None;
        let mut last: Option<kernel::Period> = None;
        // Both ends in one statement: SQLite prepares one text instead of two at every read-only
        // window of a posting. The first row of the index is the first month; the last one is one
        // more seek, made only for an account with a turnover.
        let mut ends = folds.conn().prepare_cached(
            "SELECT period,
                    (SELECT MAX(period) FROM drv_core_gl_totals WHERE org_id = ?1 AND account = ?2)
             FROM drv_core_gl_totals WHERE org_id = ?1 AND account = ?2
             ORDER BY period LIMIT 1",
        )?;
        for code in codes {
            let found: Option<(String, String)> = ends
                .query_row(rusqlite::params![org, code], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            // An account without a turnover has neither end.
            let Some((from, to)) = found else {
                continue;
            };
            let (from, to) = (parse(from)?, parse(to)?);
            if first.is_none_or(|s| from < s) {
                first = Some(from);
            }
            if last.is_none_or(|s| to > s) {
                last = Some(to);
            }
        }
        Ok(match (first, last) {
            (Some(first), Some(last)) => month.months_until(last) <= first.months_until(month) + 1,
            _ => true,
        })
    }

    /// [`ReadCtx::account_balance`] read from the folds only: the balance «now» of the account's
    /// open keys less its entries after `at` (O(open keys + the entries after `at`), not the years
    /// of the books before it). It serves an interactive use case (`report.keyBalance.list`). A
    /// query that the folds cannot serve is rejected; it is never read from every entry instead.
    pub fn account_balance_by_folds(
        &self,
        org: &Id,
        q: &AccountQuery,
        at: MomentBound,
    ) -> Result<Vec<AccBalanceRow>> {
        let chart = self.chart()?;
        let Some(codes) = self.totals_fit(q, &chart)? else {
            return Err(crate::Error::internal(format!(
                "the balance of `{}` from the folds: they do not serve the query",
                q.account
            )));
        };
        let (dr, cr) = self.gl_detail_by_totals(org, q, &codes, at, &chart, false)?;
        balance_of_detail(dr, cr, q, &chart)
    }

    /// The net balance (debit − credit) of one object of an account at a moment ([`SubcontoKey`]; a
    /// bounded read): [`ReadCtx::account_net`] of the key.
    pub fn account_net_of(&self, org: &Id, key: &SubcontoKey, at: MomentBound) -> Result<Amount> {
        // Records what class of data this read depends on, for the verdict, just as a read through
        // the posting context does (the engine or a module calls the method directly;
        // `platform::verdict::capture::of_method`).
        let _read = crate::platform::verdict::capture::method(self.capture_key(), "account_net_of");
        self.account_net(org, &key.query(), at)
    }

    /// Balance rows of one object of an account at a moment ([`SubcontoKey`]; a bounded read by the
    /// indexes of the account and its first subconto), by currency if `by_currency`:
    /// [`ReadCtx::account_balance`] of the key's query.
    pub fn account_balance_of(
        &self,
        org: &Id,
        key: &SubcontoKey,
        by_currency: bool,
        at: MomentBound,
    ) -> Result<Vec<AccBalanceRow>> {
        // Records what class of data this read depends on, for the verdict, just as a read through
        // the posting context does (the engine or a module calls the method directly;
        // `platform::verdict::capture::of_method`).
        let _read =
            crate::platform::verdict::capture::method(self.capture_key(), "account_balance_of");
        let mut q = key.query();
        q.by_currency = by_currency;
        self.account_balance(org, &q, at)
    }

    /// The net balance (debit − credit) of an account subtree at a bound.
    pub fn account_net(&self, org: &Id, q: &AccountQuery, at: MomentBound) -> Result<Amount> {
        // Records what class of data this read depends on, for the verdict, just as a read through
        // the posting context does (the engine or a module calls the method directly;
        // `platform::verdict::capture::of_method`).

        let _read = crate::platform::verdict::capture::method(self.capture_key(), "account_net");
        // The net balance is a sum for any kind of account: take it from the ledger folds when they
        // can serve the query.
        let chart = self.chart()?;
        if let Some(codes) = self.totals_fit(q, &chart)? {
            let mut plain = q.clone();
            plain.group_by_subconto = 0;
            let (dr, cr) = self.gl_detail_by_totals(org, &plain, &codes, at, &chart, true)?;
            let net: i64 =
                dr.iter().map(|r| r.amount).sum::<i64>() - cr.iter().map(|r| r.amount).sum::<i64>();
            return Ok(Amount::from_scaled(net));
        }
        let mut flat = q.clone();
        flat.group_by_subconto = 3;
        Ok(self
            .account_balance(org, &flat, at)?
            .iter()
            .map(AccBalanceRow::net)
            .sum())
    }

    /// Account turnovers for dates `from..=to` (`account_turnovers`).
    pub fn account_turnovers(
        &self,
        org: &Id,
        q: &AccountQuery,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<AccTurnoverRow>> {
        // Records what class of data this read depends on, for the verdict, just as a read through
        // the posting context does (the engine or a module calls the method directly;
        // `platform::verdict::capture::of_method`).
        let _read =
            crate::platform::verdict::capture::method(self.capture_key(), "account_turnovers");
        let chart = self.chart()?;
        self.account_turnovers_with(org, q, from, to, &chart)
    }

    pub(crate) fn account_turnovers_with(
        &self,
        org: &Id,
        q: &AccountQuery,
        from: NaiveDate,
        to: NaiveDate,
        chart: &Chart,
    ) -> Result<Vec<AccTurnoverRow>> {
        turnover_rows(self.turnover_sums(org, q, from, to, chart)?)
    }

    /// The sums of [`ReadCtx::account_turnovers_with`] by the group key of the query, without the
    /// empty ones.
    fn turnover_sums(
        &self,
        org: &Id,
        q: &AccountQuery,
        from: NaiveDate,
        to: NaiveDate,
        chart: &Chart,
    ) -> Result<BTreeMap<GroupKey, TurnoverSums>> {
        let (dr, cr) = self.gl_detail(
            org,
            q,
            Some(MomentBound::start_of_day(from)),
            Some(MomentBound::end_of_day(to)),
            Recorders::All,
            chart,
        )?;
        let key = |r: &DetailRow| {
            group_key(
                &r.account,
                &r.sub,
                &r.currency,
                q.group_by_subconto,
                q.by_currency,
            )
        };
        let mut groups: BTreeMap<GroupKey, TurnoverSums> = BTreeMap::new();
        for r in &dr {
            groups.entry(key(r)).or_default().add_debit(r);
        }
        for r in &cr {
            groups.entry(key(r)).or_default().add_credit(r);
        }

        groups.retain(|_, sums| !sums.is_empty());
        Ok(groups)
    }

    /// Balances at a bound, grouped for every leaf account by the subconto key that `key` builds
    /// from its full subconto («Деталізація»: the kinds of an account in any order,
    /// [`SubcontoDetail`]); `None` leaves that full key out. The filters, sources and currency of
    /// `q` apply; its `group_by_subconto` does not.
    ///
    /// Active and passive accounts are split once per group (net). Active-passive ones are expanded
    /// by the full detail, as in [`ReadCtx::account_balance`], but not by turnover-only subconto
    /// kinds ([`crate::app::SubcontoMode::TurnoverOnly`]): a cash flow item keeps no balance to
    /// expand by.
    pub fn account_balance_by(
        &self,
        org: &Id,
        q: &AccountQuery,
        at: MomentBound,
        chart: &Chart,
        key: &dyn Fn(&str, &Subs) -> Option<Subs>,
    ) -> Result<Vec<AccBalanceRow>> {
        let (dr, cr) = self.gl_detail(org, q, None, Some(at), Recorders::All, chart)?;
        // Net per expansion key (account, full subconto without the turnover-only kinds, currency)
        // and its group (subconto key, currency of the query).
        type Expansion = (GroupKey, Subs, Option<String>);
        let mut detail: BTreeMap<Expansion, (i64, i64, i64)> = BTreeMap::new();
        for (rows, sign) in [(dr, 1i64), (cr, -1i64)] {
            for r in rows {
                let Some(group) = key(&r.account, &r.sub) else {
                    continue;
                };
                let expand = self.expansion_key(chart, &r.account, &r.sub);
                let shown = if q.by_currency {
                    r.currency.clone()
                } else {
                    None
                };
                let e = detail
                    .entry(((r.account, expand, r.currency), group, shown))
                    .or_default();
                e.0 += sign * r.amount;
                e.1 += sign * r.qty;
                e.2 += sign * r.cur;
            }
        }
        let mut groups: BTreeMap<GroupKey, BalanceSums> = BTreeMap::new();
        for (((account, _, _), group, currency), net) in detail {
            let kind = chart.kind_of(&account)?;
            groups
                .entry((account, group, currency))
                .or_default()
                .add(kind, net);
        }

        rows_of_groups(groups, chart)
    }

    /// Turnovers for dates `from..=to` grouped by the subconto key `key` builds from the full
    /// subconto of every leaf account (see [`ReadCtx::account_balance_by`]).
    pub fn account_turnovers_by(
        &self,
        org: &Id,
        q: &AccountQuery,
        from: NaiveDate,
        to: NaiveDate,
        chart: &Chart,
        key: &dyn Fn(&str, &Subs) -> Option<Subs>,
    ) -> Result<Vec<AccTurnoverRow>> {
        let mut full = q.clone();
        full.group_by_subconto = 3;
        let mut groups: BTreeMap<GroupKey, TurnoverSums> = BTreeMap::new();
        for ((account, sub, currency), mut sums) in
            self.turnover_sums(org, &full, from, to, chart)?
        {
            let Some(group) = key(&account, &sub) else {
                continue;
            };
            // Amounts in several currencies are not added together.
            if !q.by_currency {
                sums.dr_in_currency = 0;
                sums.cr_in_currency = 0;
            }
            groups
                .entry((account, group, currency))
                .or_default()
                .add(&sums);
        }

        groups.retain(|_, sums| !sums.is_empty());
        turnover_rows(groups)
    }

    /// The full subconto of a leaf account without the values of its turnover-only kinds: the
    /// detail an active-passive account is expanded by.
    fn expansion_key(&self, chart: &Chart, account: &str, sub: &Subs) -> Subs {
        let mut out = sub.clone();
        if let Some(acc) = chart.get(account) {
            for (i, kind) in acc.subconto.iter().enumerate().take(3) {
                if self.app().is_turnover_only(kind) {
                    out[i] = None;
                }
            }
        }
        out
    }

    /// Turnovers of an account subtree against corresponding accounts (`corr_turnovers`).
    /// Entries between two sub-accounts of the subtree appear on both sides.
    pub fn corr_turnovers(
        &self,
        org: &Id,
        account: &str,
        from: NaiveDate,
        to: NaiveDate,
    ) -> Result<Vec<CorrRow>> {
        // Records what class of data this read depends on, for the verdict, just as a read through
        // the posting context does (the engine or a module calls the method directly;
        // `platform::verdict::capture::of_method`).
        let _read = crate::platform::verdict::capture::method(self.capture_key(), "corr_turnovers");
        let chart = self.chart()?;
        let codes = codes_under(&chart, account)?;
        let set: HashSet<&str> = codes.iter().map(String::as_str).collect();
        let mut p = SqlParams::new();
        let o = p.push(*org);
        let f = p.push(from);
        let t = p.push(to);
        let l1 = p.push_list(codes.iter().cloned());
        let l2 = p.push_list(codes.iter().cloned());
        let sql = format!(
            "SELECT COALESCE(dr_account, ''), COALESCE(cr_account, ''), SUM(amount) FROM led_core_gl_entries
             WHERE org_id = {o} AND date >= {f} AND date <= {t} AND (dr_account IN {l1} OR cr_account IN {l2})
             GROUP BY dr_account, cr_account"
        );
        let mut stmt = self.conn().prepare_cached(&sql)?;
        let refs = p.refs();
        let rows = stmt.query_map(refs.as_slice(), |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut acc: BTreeMap<(String, String), (i64, i64)> = BTreeMap::new();
        for row in rows {
            let (d, c, sum) = row?;
            if set.contains(d.as_str()) {
                acc.entry((d.clone(), c.clone())).or_default().0 += sum;
            }
            if set.contains(c.as_str()) {
                acc.entry((c, d)).or_default().1 += sum;
            }
        }
        Ok(acc
            .into_iter()
            .filter(|(_, (d, c))| *d != 0 || *c != 0)
            .map(|((account, corr), (d, c))| CorrRow {
                account,
                corr,
                dr: Amount::from_scaled(d),
                cr: Amount::from_scaled(c),
            })
            .collect())
    }

    /// Turnovers of an account subtree against corresponding accounts, with the subconto of both
    /// sides and (optionally) the source. Amounts keep their sign: a red storno entry gives a
    /// negative turnover on its own side. Entries between two sub-accounts of the queried subtree
    /// appear on both sides, as in [`ReadCtx::corr_turnovers`].
    ///
    /// When only the turnovers of an account by corresponding account are asked for (no analytics,
    /// source, recorder or periodicity), the whole months of the period are read from the folds
    /// (`drv_core_gl_corr_totals`, [`crate::platform::ledger::totals::BY_CORR`]: O(months × pairs of accounts),
    /// regardless of how many entries the months have) and the days of its first and last month
    /// outside those months from the entries (the income statement of a year, the previous year's
    /// income for the profit tax).
    pub fn corr_turnovers_by_subconto(
        &self,
        org: &Id,
        q: &CorrQuery,
    ) -> Result<Vec<CorrDetailRow>> {
        // Records what class of data this read depends on, for the verdict, just as a read through
        // the posting context does (the engine or a module calls the method directly;
        // `platform::verdict::capture::of_method`).
        let _read = crate::platform::verdict::capture::method(
            self.capture_key(),
            "corr_turnovers_by_subconto",
        );
        let chart = self.chart()?;
        let plain = q.group_by_subconto == 0
            && q.group_by_corr_subconto == 0
            && q.sub_filter.iter().all(Option::is_none)
            && q.corr_sub_filter.iter().all(Option::is_none)
            && !q.by_source
            && q.sources.is_empty()
            && q.exclude_sources.is_empty()
            && matches!(q.periodicity, Periodicity::None)
            && !q.by_recorder
            && !q.by_side;
        // The whole months of the period.
        let first = kernel::Period::of(q.from);
        let first = if q.from == first.first_day() {
            first
        } else {
            first.next()
        };
        let last = kernel::Period::of(q.to);
        let last = if q.to == last.last_day() {
            last
        } else {
            last.prev()
        };
        if !plain || first > last {
            return self.corr_turnovers_of_entries(org, q, &chart);
        }
        // Taken before reading the edge days, so both see one state of the books (`ledger::folds`).
        let folds = self.folds()?;
        // (account, corr) → (debit, credit)
        let mut acc: BTreeMap<(String, String), (i64, i64)> = BTreeMap::new();
        let mut add = |rows: Vec<CorrDetailRow>| {
            for r in rows {
                let e = acc.entry((r.account, r.corr)).or_default();
                e.0 += r.dr.to_scaled();
                e.1 += r.cr.to_scaled();
            }
        };
        if q.from < first.first_day() {
            let mut edge = q.clone();
            edge.to = first.prev().last_day();
            add(self.corr_turnovers_of_entries(org, &edge, &chart)?);
        }
        if last.last_day() < q.to {
            let mut edge = q.clone();
            edge.from = last.next().first_day();
            add(self.corr_turnovers_of_entries(org, &edge, &chart)?);
        }
        let mut p = SqlParams::new();
        let o = p.push(*org);
        let own = p.push_list(codes_under(&chart, &q.account)?);
        let f = p.push(first.to_string());
        let t = p.push(last.to_string());
        let mut text = format!(
            "SELECT account, corr, SUM(dr_amount), SUM(cr_amount) FROM drv_core_gl_corr_totals
              WHERE org_id = {o} AND account IN {own} AND period BETWEEN {f} AND {t}"
        );
        if let Some(c) = &q.corr {
            let l = p.push_list(codes_under(&chart, c)?);
            text.push_str(&format!(" AND corr IN {l}"));
        }
        text.push_str(" GROUP BY account, corr");
        {
            let mut stmt = folds.conn().prepare_cached(&text)?;
            let refs = p.refs();
            let mut rows = stmt.query(refs.as_slice())?;
            while let Some(r) = rows.next()? {
                let e = acc.entry((r.get(0)?, r.get(1)?)).or_default();
                e.0 += r.get::<_, i64>(2)?;
                e.1 += r.get::<_, i64>(3)?;
            }
        }
        Ok(acc
            .into_iter()
            .filter(|(_, (d, c))| *d != 0 || *c != 0)
            .map(|((account, corr), (d, c))| CorrDetailRow {
                account,
                sub: Default::default(),
                corr,
                corr_sub: Default::default(),
                source: None,
                period: None,
                recorder: None,
                dr: Amount::from_scaled(d),
                cr: Amount::from_scaled(c),
                carrier: None,
                dims: CarriedDims::NONE,
            })
            .collect())
    }

    /// The turnovers of [`ReadCtx::corr_turnovers_by_subconto`] read from the ledger rows
    /// (`led_core_gl_entries`): what the correspondence fold (`drv_core_gl_corr_totals`, whole
    /// months by account and correspondent) does not hold, namely queries with analytics, sources,
    /// periodicity or recorders, and the days of the months at the edges of the period. It is not a
    /// second way to read the fold: the proptest in `saldo.rs` uses it as the reference to compare
    /// the fold with.
    pub(in crate::platform::ledger) fn corr_turnovers_of_entries(
        &self,
        org: &Id,
        q: &CorrQuery,
        chart: &Chart,
    ) -> Result<Vec<CorrDetailRow>> {
        let own = codes_under(chart, &q.account)?;
        let corr_codes = match &q.corr {
            Some(c) => Some(codes_under(chart, c)?),
            None => None,
        };
        let mut acc: BTreeMap<CorrKey, (i64, i64)> = BTreeMap::new();
        for (own_side, other) in [("dr", "cr"), ("cr", "dr")] {
            let mut p = SqlParams::new();
            let o = p.push(*org);
            let f = p.push(q.from);
            let t = p.push(q.to);
            let list = p.push_list(own.iter().cloned());
            let mut conds = vec![
                format!("org_id = {o}"),
                format!("date >= {f}"),
                format!("date <= {t}"),
                format!("{own_side}_account IN {list}"),
            ];
            if let Some(codes) = &corr_codes {
                let l = p.push_list(codes.iter().cloned());
                // `+`: the other side's term uses no index, so the search goes by the own side's
                // index, in whatever order the indexes were created (`golden_tests::plans`)
                conds.push(format!("+{other}_account IN {l}"));
            }
            for (i, v) in q.sub_filter.iter().enumerate() {
                if let Some(v) = v {
                    let ph = p.push(v.clone());
                    conds.push(format!("{own_side}_sub{} = {ph}", sql::int(i + 1)));
                }
            }
            for (i, v) in q.corr_sub_filter.iter().enumerate() {
                if let Some(v) = v {
                    let ph = p.push(v.clone());
                    conds.push(format!("+{other}_sub{} = {ph}", sql::int(i + 1)));
                }
            }
            source_conds(&mut p, &mut conds, &q.sources, &q.exclude_sources);
            // Uses the same period expressions as the register turnovers (`registers.rs`).
            let period_col = match q.periodicity {
                Periodicity::None => "NULL",
                Periodicity::Day => "date",
                Periodicity::Month => "substr(date, 1, 7) || '-01'",
            };
            let recorder_col = if q.by_recorder { "recorder_id" } else { "NULL" };
            let carrier_col = match (q.by_side, own_side) {
                (false, _) => "NULL",
                (true, "dr") => "dr_carrier",
                (true, _) => "cr_carrier",
            };
            let dims_col = match (q.by_side, own_side) {
                (false, _) => "NULL",
                (true, "dr") => "dr_dims",
                (true, _) => "cr_dims",
            };
            let sql = format!(
                "SELECT {own_side}_account, {own_side}_sub1, {own_side}_sub2, {own_side}_sub3,
                        COALESCE({other}_account, ''), {other}_sub1, {other}_sub2, {other}_sub3,
                        source, {period_col}, {recorder_col}, {carrier_col}, {dims_col}, SUM(amount)
                 FROM led_core_gl_entries WHERE {}
                 GROUP BY {own_side}_account, {own_side}_sub1, {own_side}_sub2, {own_side}_sub3,
                          {other}_account, {other}_sub1, {other}_sub2, {other}_sub3, source,
                          {period_col}, {recorder_col}, {carrier_col}, {dims_col}",
                conds.join(" AND ")
            );
            let mut stmt = self.conn().prepare_cached(&sql)?;
            let refs = p.refs();
            let rows = stmt.query_map(refs.as_slice(), corr_row)?;
            for row in rows {
                let (key, sum) = corr_key(row?, q);
                let e = acc.entry(key).or_default();
                if own_side == "dr" {
                    e.0 += sum;
                } else {
                    e.1 += sum;
                }
            }
        }
        Ok(corr_detail_rows(acc))
    }

    /// The entries of one object of an account ([`SubcontoKey`]; a bounded read by the indexes of
    /// the account and its first subconto), dated `from..=to` if given, in the order of
    /// [`ReadCtx::gl_entries`].
    pub fn key_entries(
        &self,
        org: &Id,
        key: &SubcontoKey,
        from: Option<NaiveDate>,
        to: Option<NaiveDate>,
    ) -> Result<Vec<StoredGlEntry>> {
        // Records what class of data this read depends on, for the verdict, just as a read through
        // the posting context does (the engine or a module calls the method directly;
        // `platform::verdict::capture::of_method`).
        let _read = crate::platform::verdict::capture::method(self.capture_key(), "key_entries");
        let q = key.query();
        self.gl_entries(&EntryQuery {
            org: Some(*org),
            from,
            to,
            account: Some(q.account),
            sub_filter: q.sub_filter,
            ..Default::default()
        })
    }

    /// Lists the entries ordered by moment and line.
    pub fn gl_entries(&self, q: &EntryQuery) -> Result<Vec<StoredGlEntry>> {
        // Records what class of data this read depends on, for the verdict, just as a read through
        // the posting context does (the engine or a module calls the method directly;
        // `platform::verdict::capture::of_method`).

        let _read = crate::platform::verdict::capture::method(self.capture_key(), "gl_entries");
        let chart = if q.account.is_some() || q.dr.is_some() || q.cr.is_some() {
            Some(self.chart()?)
        } else {
            None
        };
        let mut p = SqlParams::new();
        let sql = gl_entries_sql(q, chart.as_ref(), &mut p)?;
        let mut stmt = self.conn().prepare_cached(&sql)?;
        let refs = p.refs();
        let rows = stmt.query_map(refs.as_slice(), stored_entry)?;
        let mut out: Vec<StoredGlEntry> = rows.collect::<rusqlite::Result<_>>()?;
        let app = self.app();
        in_step_order(
            &mut out,
            |a, b| a.moment == b.moment && a.recorder_id == b.recorder_id,
            |e| source_rank_of(app, &e.source),
        );
        Ok(out)
    }

    /// An organization's entries with an account (and its sub-accounts) on either side, dated
    /// `from..=to`, with source `source` when given, in the order of [`ReadCtx::gl_entries`]. It
    /// reads by the side indexes `(org_id, account, date)` (`led_core_gl_entries__ix_dr`, `_cr`),
    /// so it is bounded by account × period and never reads all of the organization's entries (the
    /// test `account_entries_read_by_the_indexes_of_the_sides`).
    pub fn account_entries(
        &self,
        org: &Id,
        account: &str,
        from: NaiveDate,
        to: NaiveDate,
        source: Option<&str>,
    ) -> Result<Vec<StoredGlEntry>> {
        // Records what class of data this read depends on, for the verdict, just as a read through
        // the posting context does (the engine or a module calls the method directly;
        // `platform::verdict::capture::of_method`).
        let _read =
            crate::platform::verdict::capture::method(self.capture_key(), "account_entries");
        self.gl_entries(&account_entries_query(org, account, from, to, source))
    }

    /// The net balance (debit − credit) of an account at a moment by its second subconto alone,
    /// such as the goods of one store on 282 (subconto «item, warehouse») without the item. It
    /// reads by the partial indexes of the second subconto (`led_core_gl_entries__ix_dr_sub2`,
    /// `_cr_sub2`), bounded by the store. It works only for the accounts of
    /// these indexes ([`Keyed`]); another account is an error, since it would read every entry of
    /// the account. [`ReadCtx::account_net`] of the query `sub(1, second)` gives the same amount.
    pub fn account_net_by_second(
        &self,
        org: &Id,
        account: &str,
        second: AnyItemRef,
        at: MomentBound,
    ) -> Result<Amount> {
        // Records what class of data this read depends on, for the verdict, just as a read through
        // the posting context does (the engine or a module calls the method directly;
        // `platform::verdict::capture::of_method`).
        let _read =
            crate::platform::verdict::capture::method(self.capture_key(), "account_net_by_second");
        let mut total = 0i64;
        for (side, sign) in [("dr", 1i64), ("cr", -1i64)] {
            let mut p = SqlParams::new();
            let sql = by_subconto_sql(
                Keyed::SECOND,
                side,
                account,
                org,
                Some(second),
                None,
                at,
                &mut p,
            )?;
            total += sign * self.sum_of(&sql, &p)?;
        }
        Ok(Amount::from_scaled(total))
    }

    /// The turnovers `(debit, credit)` of an account by its third subconto alone, in the moments
    /// after `after` (`None`: from the start) through `through`, such as one object of costs on 23
    /// (subconto «expense item, division, product») across every expense item and division. It
    /// reads by the partial indexes of the third subconto (`led_core_gl_entries__ix_dr_sub3`,
    /// `_cr_sub3`), bounded by the object; the balance is their difference from the start. `third`
    /// `None` means the entries without a third subconto (the pool «без об'єкта» of 23), read by
    /// the same index (`IS NULL`). It works only for the accounts of these indexes ([`Keyed`])
    /// (another account is an error); [`ReadCtx::account_net`] of the query `sub(2, third)` gives
    /// the same balance.
    pub fn account_turnover_by_third(
        &self,
        org: &Id,
        account: &str,
        third: Option<AnyItemRef>,
        after: Option<MomentBound>,
        through: MomentBound,
    ) -> Result<(Amount, Amount)> {
        // Records what class of data this read depends on, for the verdict, just as a read through
        // the posting context does (the engine or a module calls the method directly;
        // `platform::verdict::capture::of_method`).
        let _read = crate::platform::verdict::capture::method(
            self.capture_key(),
            "account_turnover_by_third",
        );
        let mut sums = [0i64; 2];
        for (i, side) in ["dr", "cr"].into_iter().enumerate() {
            let mut p = SqlParams::new();
            let sql = by_subconto_sql(
                Keyed::THIRD,
                side,
                account,
                org,
                third,
                after,
                through,
                &mut p,
            )?;
            sums[i] = self.sum_of(&sql, &p)?;
        }
        Ok((Amount::from_scaled(sums[0]), Amount::from_scaled(sums[1])))
    }

    /// Runs a query of [`by_subconto_sql`] and returns its single sum.
    fn sum_of(&self, sql: &str, p: &SqlParams) -> Result<i64> {
        let refs = p.refs();
        Ok(self
            .conn()
            .prepare_cached(sql)?
            .query_row(refs.as_slice(), |r| r.get(0))?)
    }
}

/// A subconto that keys the reads of some accounts by its partial indexes, one on each side
/// (`led_core_gl_entries__ix_dr_sub2`, `_cr_sub2`…). The declaration of the table
/// ([`GL_ENTRIES`](crate::platform::storage::tables::GL_ENTRIES)) names the account of each index
/// in its condition (`<side>_account = '<code>'`), and the reads take it from there.
#[derive(Clone, Copy)]
struct Keyed {
    /// The subconto number (column `<side>_sub<n>`).
    n: u8,
    read: &'static str,
}

impl Keyed {
    /// 282 «Товари в торгівлі» by store (subconto «item, warehouse»; the average markup of a store,
    /// П(С)БО 9 п. 22).
    const SECOND: Keyed = Keyed {
        n: 2,
        read: "account_net_by_second",
    };
    /// 23 «Виробництво» by object of costs (subconto «expense item, division, product»; the work in
    /// progress of a service is counted by its object).
    const THIRD: Keyed = Keyed {
        n: 3,
        read: "account_turnover_by_third",
    };

    /// The condition of the partial index of `account` on `side`; an account without such an index
    /// is refused, since the read would scan every entry of the account.
    fn condition(self, side: &'static str, account: &str) -> Result<sql::Sql> {
        use crate::platform::storage::tables::GL_ENTRIES;

        // The declaration does not change while the program runs: its text is built once.
        static CONDITIONS: LazyLock<BTreeMap<&str, sql::Sql>> = LazyLock::new(|| {
            ["dr_sub2", "cr_sub2", "dr_sub3", "cr_sub3"]
                .into_iter()
                .filter_map(|ix| Some((ix, sql::index_condition(&GL_ENTRIES, ix)?)))
                .collect()
        });
        CONDITIONS
            .get(format!("{side}_sub{}", self.n).as_str())
            .filter(|c| c.sql_text() == format!("{side}_account = '{account}'"))
            .cloned()
            .ok_or_else(|| {
                Error::Internal(format!(
                    "{}: рахунок {account} не має індексу {}-ї аналітики",
                    self.read, self.n
                ))
            })
    }
}

/// The query of [`ReadCtx::account_entries`].
fn account_entries_query(
    org: &Id,
    account: &str,
    from: NaiveDate,
    to: NaiveDate,
    source: Option<&str>,
) -> EntryQuery {
    EntryQuery {
        org: Some(*org),
        from: Some(from),
        to: Some(to),
        account: Some(account.to_string()),
        source: source.map(MovementSource::from),
        ..Default::default()
    }
}

/// The sum of one side of an account by a keyed subconto ([`ReadCtx::account_net_by_second`],
/// [`ReadCtx::account_turnover_by_third`]) in the moments after `after` through `through`, with the
/// account written as the literal of its partial index predicate.
#[expect(
    clippy::too_many_arguments,
    reason = "the parts of one query of the two reads; a struct of them would only name them again"
)]
fn by_subconto_sql(
    keyed: Keyed,
    side: &'static str,
    account: &str,
    org: &Id,
    key: Option<AnyItemRef>,
    after: Option<MomentBound>,
    through: MomentBound,
    p: &mut SqlParams,
) -> Result<String> {
    let of_account = keyed.condition(side, account)?;
    let n = sql::int(keyed.n);
    let o = p.push(*org);
    // Without a key, take the entries without this subconto (NULL), by the same partial index.
    let k = match key {
        Some(key) => format!("= {}", p.push(key.id().to_string())),
        None => "IS NULL".to_string(),
    };
    let mut bound = p.included(through, "");
    if let Some(after) = after {
        bound = format!("{bound} AND {}", p.excluded(after, ""));
    }
    // INDEXED BY: use the partial index in any database, with or without statistics; without them
    // SQLite uses the account index (every entry of the account) for the entries without the
    // subconto
    Ok(format!(
        "SELECT COALESCE(SUM(amount), 0) FROM led_core_gl_entries
         INDEXED BY led_core_gl_entries__ix_{side}_sub{n}
         WHERE org_id = {o} AND {} AND {side}_sub{n} {k} AND {bound}",
        of_account.sql_text()
    ))
}

/// The SQL of [`ReadCtx::gl_entries`] (its parameters go into `p`); `chart` is given when the query
/// names an account.
fn gl_entries_sql(q: &EntryQuery, chart: Option<&Chart>, p: &mut SqlParams) -> Result<String> {
    let mut conds: Vec<String> = Vec::new();
    // An account of an organization is read by the sides (below), the organization there.
    if let Some(o) = &q.org
        && q.account.is_none()
    {
        let ph = p.push(*o);
        conds.push(format!("org_id = {ph}"));
    }
    if let Some(f) = q.from {
        let ph = p.push(f);
        conds.push(format!("date >= {ph}"));
    }
    if let Some(t) = q.to {
        let ph = p.push(t);
        conds.push(format!("date <= {ph}"));
    }
    if let Some(r) = &q.recorder {
        let ph = p.push(*r);
        conds.push(format!("recorder_id = {ph}"));
    }
    if let Some(s) = &q.source {
        let ph = p.push(s.clone());
        conds.push(format!("source = {ph}"));
    }
    source_conds(p, &mut conds, &q.sources, &q.exclude_sources);
    if let (Some(chart), Some(a)) = (&chart, &q.account) {
        let codes = codes_under(chart, a)?;
        let side_cond = |side: &str, p: &mut SqlParams| {
            let list = p.push_list(codes.iter().cloned());
            let mut c = vec![format!("{side}_account IN {list}")];
            for (i, f) in q.sub_filter.iter().enumerate() {
                if let Some(v) = f {
                    let ph = p.push(v.clone());
                    c.push(format!("{side}_sub{} = {ph}", sql::int(i + 1)));
                }
            }
            format!("({})", c.join(" AND "))
        };
        let debit = side_cond("dr", p);
        let credit = side_cond("cr", p);
        // Each side is searched by its own index (`led_core_gl_entries__ix_dr`, `_cr`, `_dr_sub`,
        // `_cr_sub`: organization, account, first subconto, date), and the rows are then read by
        // id. With `org_id = ? AND (debit OR credit)`, SQLite (the databases are not ANALYZEd)
        // would read every entry of the organization by the organization alone: ≈ 75 ms a query on
        // a full database, and the depreciation of one month runs 56 queries. The rows are the same
        // (the ids of either side), and the ORDER BY below sets their order.
        if let Some(o) = &q.org {
            let mut within = vec![format!("org_id = {}", p.push(*o))];
            if let Some(f) = q.from {
                let ph = p.push(f);
                within.push(format!("date >= {ph}"));
            }
            if let Some(t) = q.to {
                let ph = p.push(t);
                within.push(format!("date <= {ph}"));
            }
            let within = within.join(" AND ");
            conds.push(format!(
                "id IN (SELECT id FROM led_core_gl_entries WHERE {within} AND {debit} \
                 UNION ALL SELECT id FROM led_core_gl_entries WHERE {within} AND {credit})"
            ));
        } else {
            conds.push(format!("({debit} OR {credit})"));
        }
    }
    if let Some(ids) = &q.ids {
        let list = p.push_list(ids.iter().copied());
        conds.push(format!("id IN {list}"));
    }
    let dr = match (&chart, &q.dr) {
        (Some(chart), Some(a)) => Some(codes_under(chart, a)?),
        _ => None,
    };
    let cr = match (&chart, &q.cr) {
        (Some(chart), Some(a)) => Some(codes_under(chart, a)?),
        _ => None,
    };
    // When both sides are named, SQLite estimates the indexes `led_core_gl_entries__ix_dr` and
    // `_cr` equally (the databases have no statistics) and would break the tie by the order they
    // were created in (`golden_tests::plans`). The side with the shorter list (the debit if they
    // are equal) searches by its index; the other is only a filter (`+`: no index takes the term),
    // and the rows are the same.
    let by_credit = matches!((&dr, &cr), (Some(d), Some(c)) if c.len() < d.len());
    let both = dr.is_some() && cr.is_some();
    let dr_plus = if both && by_credit { "+" } else { "" };
    let cr_plus = if both && !by_credit { "+" } else { "" };
    if let Some(codes) = dr {
        let list = p.push_list(codes);
        conds.push(format!("{dr_plus}dr_account IN {list}"));
    }
    if let Some(codes) = cr {
        let list = p.push_list(codes);
        conds.push(format!("{cr_plus}cr_account IN {list}"));
    }
    let where_sql = if conds.is_empty() {
        "1".to_string()
    } else {
        conds.join(" AND ")
    };
    let limit = match q.limit {
        Some(l) => format!(" LIMIT {}", sql::int(l.max(0))),
        None => String::new(),
    };
    // Select every column of the declaration and read it by its position ([`stored_entry`]).
    // `ReadCtx::gl_entries` then puts a document's entries in the order they were written: its own
    // first, then the closing steps in their order, not by the text of their codes. This is done in
    // Rust, not SQL, because a rank in `ORDER BY` would cost every query of the books an expression
    // per row. A page (`limit`) is cut in SQL order and ordered within itself.
    Ok(format!(
        "SELECT {cols} FROM led_core_gl_entries WHERE {where_sql}
         ORDER BY date, seq, recorder_id, source <> 'primary', source, line_no, id{limit}",
        cols = GlEntryRow::SELECT,
    ))
}

impl ReadCtx<'_> {
    /// The turnovers of the leaf accounts under `account` from `from` (`None`: from the beginning)
    /// to the end of `to`, by the function account they belong to ([`GlEntry::origin`]): the debits
    /// that carry an origin, and every credit, keyed by its origin or, without one, by the
    /// corresponding debit account and its subconto (the write-off «Дт 92 Кт 811» belongs to 92).
    /// Entries of the document `skip` (the closing being written) are left out. The class 8 closing
    /// writes off what is left per function account, with its cost object and set
    /// (`origin_carrier`, `origin_dims`).
    pub fn origin_turnovers(
        &self,
        org: &Id,
        account: &str,
        from: Option<NaiveDate>,
        to: NaiveDate,
        skip: Option<AnyDocRef>,
    ) -> Result<Vec<OriginTurnover>> {
        let chart = self.chart()?;
        let codes = codes_under(&chart, account)?;
        if codes.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for debit in [true, false] {
            let mut p = SqlParams::new();
            let org_ph = p.push(*org);
            let to_ph = p.push(to);
            let list = p.push_list(codes.iter().cloned());
            let mut window = String::new();
            if let Some(from) = from {
                window.push_str(&format!(" AND date >= {}", p.push(from)));
            }
            if let Some(skip) = skip {
                window.push_str(&format!(" AND recorder_id <> {}", p.push(skip.id())));
            }
            // The side being read and the origin a row on it belongs to: its own or, for a credit
            // without one, the corresponding debit account and its subconto; a debit without an
            // origin is left out.
            let side = if debit { "dr" } else { "cr" };
            let other = if debit { "cr" } else { "dr" };
            let with_origin = if debit {
                " AND origin_account IS NOT NULL"
            } else {
                ""
            };
            let sql = format!(
                "SELECT {side}_account, {side}_sub1, {side}_sub2, {side}_sub3,
                        COALESCE(origin_account, {other}_account),
                        CASE WHEN origin_account IS NULL THEN {other}_sub1 ELSE origin_sub1 END,
                        CASE WHEN origin_account IS NULL THEN {other}_sub2 ELSE origin_sub2 END,
                        CASE WHEN origin_account IS NULL THEN {other}_sub3 ELSE origin_sub3 END,
                        CASE WHEN origin_account IS NULL THEN {other}_carrier ELSE origin_carrier END,
                        CASE WHEN origin_account IS NULL THEN {other}_dims ELSE origin_dims END,
                        SUM(amount)
                 FROM led_core_gl_entries
                 WHERE org_id = {org_ph} AND date <= {to_ph} AND {side}_account IN {list}{with_origin}{window}
                 GROUP BY 1, 2, 3, 4, 5, 6, 7, 8, 9, 10"
            );
            let mut stmt = self.conn().prepare_cached(&sql)?;
            let refs = p.refs();
            let rows = stmt.query_map(refs.as_slice(), |r| {
                Ok(OriginTurnover {
                    account: r.get(0)?,
                    sub: [r.get(1)?, r.get(2)?, r.get(3)?],
                    debit,
                    origin: EntryOrigin {
                        account: match r.get::<_, Option<String>>(4)? {
                            Some(code) => Account::stored(code),
                            // A one-sided entry of an off-balance account.
                            None => Account::NONE,
                        },
                        sub: [r.get(5)?, r.get(6)?, r.get(7)?],
                        carrier: r.get(8)?,
                        dims: r.get(9)?,
                    },
                    amount: Amount::from_scaled(r.get(10)?),
                })
            })?;
            out.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
        }
        Ok(out)
    }

    /// All entries of a document (primary and derived).
    pub fn recorder_entries(&self, recorder: &Id) -> Result<Vec<StoredGlEntry>> {
        // Records what class of data this read depends on, for the verdict, just as a read through
        // the posting context does (the engine or a module calls the method directly;
        // `platform::verdict::capture::of_method`).
        let _read =
            crate::platform::verdict::capture::method(self.capture_key(), "recorder_entries");
        self.gl_entries(&EntryQuery {
            recorder: Some(*recorder),
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod key_read_tests {
    use super::*;
    use crate::testing::TestApp;

    fn date(s: &str) -> NaiveDate {
        kernel::parse_date(s).unwrap()
    }

    fn plan(t: &TestApp, sql: &str, p: &SqlParams) -> Vec<String> {
        let refs = p.refs();
        t.conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map(refs.as_slice(), |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// A month of an account's entries is read by each side's `(org_id, account, date)` index,
    /// never by the organization alone and never by a scan.
    #[test]
    fn account_entries_read_by_the_indexes_of_the_sides() {
        let t = TestApp::new();
        let chart = t.read(|ctx| ctx.chart());
        for source in [None, Some("retail.markup")] {
            let q = account_entries_query(
                &Id::new(),
                "282",
                date("2026-03-01"),
                date("2026-03-31"),
                source,
            );
            let mut p = SqlParams::new();
            let sql = gl_entries_sql(&q, Some(&chart), &mut p).unwrap();
            let plan = plan(&t, &sql, &p);
            for side in ["dr", "cr"] {
                let by_index = format!(
                    "SEARCH led_core_gl_entries USING COVERING INDEX led_core_gl_entries__ix_{side} \
                     (org_id=? AND {side}_account=? AND date>? AND date<?)"
                );
                assert!(plan.contains(&by_index), "{side}: {plan:?}");
            }
            assert!(!plan.iter().any(|l| l.starts_with("SCAN")), "{plan:?}");
        }
    }

    /// A store's balance on 282 is read only by the partial index of the second subconto on each
    /// side.
    #[test]
    fn the_balance_by_the_second_subconto_reads_its_partial_index() {
        let t = TestApp::new();
        for side in ["dr", "cr"] {
            let mut p = SqlParams::new();
            let sql = by_subconto_sql(
                Keyed::SECOND,
                side,
                "282",
                &Id::new(),
                Some(AnyItemRef(Id::new())),
                None,
                MomentBound::end_of_day(date("2026-03-31")),
                &mut p,
            )
            .unwrap();
            let plan = plan(&t, &sql, &p);
            assert_eq!(plan.len(), 1, "{plan:?}");
            assert!(
                plan[0].starts_with(&format!(
                    "SEARCH led_core_gl_entries USING INDEX led_core_gl_entries__ix_{side}_sub2 \
                     (org_id=? AND {side}_sub2=? AND "
                )),
                "{plan:?}"
            );
        }
    }

    /// A store's balance by the second subconto equals the balance of the query `sub(1, store)`
    /// (every item of the store, without another store or a later entry); another account is
    /// rejected, not scanned.
    #[test]
    fn the_balance_by_the_second_subconto_is_the_balance_of_the_query() {
        let mut t = TestApp::new();
        let org = t.org("ТОВ «Магазин»");
        let (i1, i2, w1, w2) = (Id::new(), Id::new(), Id::new(), Id::new());
        t.legacy_entry(org, "2026-03-02", "282", [Some(i1), Some(w1), None], "100");
        t.legacy_entry(org, "2026-03-03", "282", [Some(i2), Some(w1), None], "50");
        t.legacy_entry(org, "2026-03-04", "282", [Some(i1), Some(w2), None], "70");
        t.legacy_entry(org, "2026-04-02", "282", [Some(i1), Some(w1), None], "9");
        // A credit of the first store: the debit side of a legacy entry moved to the credit.
        let credit = t.legacy_entry(org, "2026-03-05", "282", [Some(i2), Some(w1), None], "30");
        crate::platform::write_guard::platform_write(|| {
            t.conn.execute(
                "UPDATE led_core_gl_entries SET cr_account = dr_account, cr_sub1 = dr_sub1,
                    cr_sub2 = dr_sub2, cr_sub3 = dr_sub3, dr_account = '92', dr_sub1 = NULL,
                    dr_sub2 = NULL, dr_sub3 = NULL
                 WHERE recorder_id = ?1",
                [credit.to_string()],
            )
        })
        .unwrap();
        // The raw rewrite of the entry bypasses the writer, so the derived totals are rebuilt, as
        // `legacy_entry` does after its own insert.
        crate::platform::storage::tiers::rebuild_all(&t.app, &mut t.conn)
            .expect("rebuild the derived data");
        let at = MomentBound::end_of_day(date("2026-03-31"));
        for (w, expected) in [(w1, "120"), (w2, "70")] {
            let by_key = t.read(|ctx| ctx.account_net_by_second(&org, "282", AnyItemRef(w), at));
            let by_query =
                t.read(|ctx| ctx.account_net(&org, &AccountQuery::new("282").sub(1, w), at));
            assert_eq!(by_key, by_query);
            assert_eq!(by_key, expected.parse::<Amount>().unwrap());
        }
        let refused = by_subconto_sql(
            Keyed::SECOND,
            "dr",
            "281",
            &org,
            Some(AnyItemRef(w1)),
            None,
            at,
            &mut SqlParams::new(),
        );
        assert!(refused.is_err());
    }

    /// The turnovers of an object of costs on 23 are read only by the partial index of the third
    /// subconto on each side, both from the start and within a window.
    #[test]
    fn the_turnovers_by_the_third_subconto_read_their_partial_index() {
        let t = TestApp::new();
        let object = Id::new();
        for (key, after) in [
            (Some(AnyItemRef(object)), None),
            (
                Some(AnyItemRef(object)),
                Some(MomentBound::end_of_day(date("2026-02-28"))),
            ),
            // The pool «без об'єкта»: the entries without the third subconto.
            (None, None),
        ] {
            for side in ["dr", "cr"] {
                let mut p = SqlParams::new();
                let sql = by_subconto_sql(
                    Keyed::THIRD,
                    side,
                    "23",
                    &Id::new(),
                    key,
                    after,
                    MomentBound::end_of_day(date("2026-03-31")),
                    &mut p,
                )
                .unwrap();
                let plan = plan(&t, &sql, &p);
                assert_eq!(plan.len(), 1, "{plan:?}");
                assert!(
                    plan[0].starts_with(&format!(
                        "SEARCH led_core_gl_entries USING INDEX led_core_gl_entries__ix_{side}_sub3 \
                         (org_id=? AND {side}_sub3=? AND "
                    )),
                    "{plan:?}"
                );
            }
        }
    }

    /// A cost object's turnovers by the third subconto equal those of the query `sub(2, object)`
    /// (every expense item and division, without another object, an entry before the window or a
    /// later one); from the start, their difference is its balance; another account is rejected,
    /// not scanned.
    #[test]
    fn the_turnovers_by_the_third_subconto_are_those_of_the_query() {
        let mut t = TestApp::new();
        let org = t.org("ТОВ «Послуги»");
        let (e1, e2, d1, o1, o2) = (Id::new(), Id::new(), Id::new(), Id::new(), Id::new());
        t.legacy_entry(
            org,
            "2026-02-10",
            "23",
            [Some(e1), Some(d1), Some(o1)],
            "40",
        );
        t.legacy_entry(
            org,
            "2026-03-02",
            "23",
            [Some(e1), Some(d1), Some(o1)],
            "100",
        );
        t.legacy_entry(org, "2026-03-03", "23", [Some(e2), None, Some(o1)], "50");
        t.legacy_entry(
            org,
            "2026-03-04",
            "23",
            [Some(e1), Some(d1), Some(o2)],
            "70",
        );
        t.legacy_entry(org, "2026-04-02", "23", [Some(e1), Some(d1), Some(o1)], "9");
        // A credit of the first object: the debit side of a legacy entry moved to the credit.
        let credit = t.legacy_entry(
            org,
            "2026-03-05",
            "23",
            [Some(e2), Some(d1), Some(o1)],
            "30",
        );
        crate::platform::write_guard::platform_write(|| {
            t.conn.execute(
                "UPDATE led_core_gl_entries SET cr_account = dr_account, cr_sub1 = dr_sub1,
                    cr_sub2 = dr_sub2, cr_sub3 = dr_sub3, dr_account = '903', dr_sub1 = NULL,
                    dr_sub2 = NULL, dr_sub3 = NULL
                 WHERE recorder_id = ?1",
                [credit.to_string()],
            )
        })
        .unwrap();
        // The «без об'єкта» pool: costs without a third subconto, one of them after the moment.
        t.legacy_entry(org, "2026-03-06", "23", [Some(e1), Some(d1), None], "25");
        t.legacy_entry(org, "2026-04-03", "23", [Some(e2), None, None], "7");
        let from = MomentBound::end_of_day(date("2026-02-28"));
        let at = MomentBound::end_of_day(date("2026-03-31"));
        let a = |v: &str| v.parse::<Amount>().unwrap();
        // The reference: the balance rows of 23 by all three subcontos, netted over the rows of one
        // third subconto.
        let rows =
            t.read(|ctx| ctx.account_balance(&org, &AccountQuery::new("23").by_subconto(3), at));
        let net_of = |third: Option<Id>| -> Amount {
            let third = third.map(|o| o.to_string());
            rows.iter()
                .filter(|r| r.sub[2] == third)
                .map(AccBalanceRow::net)
                .sum()
        };
        for (o, window, balance) in [
            (Some(o1), (a("150"), a("30")), a("160")),
            (Some(o2), (a("70"), a("0")), a("70")),
            (None, (a("25"), a("0")), a("25")),
        ] {
            let in_window = t.read(|ctx| {
                ctx.account_turnover_by_third(&org, "23", o.map(AnyItemRef), Some(from), at)
            });
            assert_eq!(in_window, window);
            let (dr, cr) = t
                .read(|ctx| ctx.account_turnover_by_third(&org, "23", o.map(AnyItemRef), None, at));
            if let Some(o) = o {
                let by_query =
                    t.read(|ctx| ctx.account_net(&org, &AccountQuery::new("23").sub(2, o), at));
                assert_eq!(dr - cr, by_query);
            }
            assert_eq!(dr - cr, net_of(o));
            assert_eq!(dr - cr, balance);
        }
        let refused = by_subconto_sql(
            Keyed::THIRD,
            "dr",
            "20",
            &org,
            Some(AnyItemRef(o1)),
            None,
            at,
            &mut SqlParams::new(),
        );
        assert!(refused.is_err());
    }

    /// The partial indexes
    /// name a single code (`<side>_account = '282'`, `'23'`), while the reads of an account take
    /// its subtree (`codes_under`), so the two agree only while the keyed accounts stay leaves.
    /// They are leaves of the program's chart, and an organization cannot open a sub-account under
    /// a leaf (the setup rejects it, `accounting::setup::draft`). A keyed account that gets
    /// sub-accounts in the program's chart must lose its partial indexes.
    #[test]
    fn the_subconto_keyed_accounts_are_leaves_of_the_chart() {
        let t = TestApp::new();
        let chart = t.read(|ctx| ctx.chart());
        for code in ["282", "23"] {
            assert!(chart.get(code).is_some(), "{code}");
            assert!(chart.is_leaf(code), "{code}");
        }
    }

    /// The reads take the account of a keyed subconto from the declaration of the table: each side
    /// has the partial index, and its condition names the same account.
    #[test]
    fn the_keyed_accounts_are_those_of_the_partial_indexes() {
        for (keyed, account) in [(Keyed::SECOND, "282"), (Keyed::THIRD, "23")] {
            for side in ["dr", "cr"] {
                let condition = keyed.condition(side, account).unwrap();
                assert_eq!(
                    condition.sql_text(),
                    format!("{side}_account = '{account}'")
                );
                assert!(keyed.condition(side, "281").is_err());
            }
        }
    }
}

#[cfg(test)]
mod damaged_books_tests {
    use super::*;
    use crate::accounting::chart::chart_291;

    fn chart() -> Chart {
        Chart::from_accounts(chart_291())
    }

    fn group(account: &str, currency: Option<&str>) -> GroupKey {
        (
            account.into(),
            Subs::default(),
            currency.map(str::to_string),
        )
    }

    /// Books with a damaged currency code or an account outside the chart fail the read: a blank
    /// currency or a kind by default would show a wrong balance as a right one.
    #[test]
    fn damaged_books_fail_the_read_of_balances() {
        let sums = BalanceSums {
            net: 10_000,
            in_currency: 10_000,
            ..BalanceSums::default()
        };
        let read = |key| rows_of_groups(BTreeMap::from([(key, sums)]), &chart());

        let rows = read(group("312", Some("USD"))).unwrap();
        assert_eq!(
            rows[0].in_currency,
            Some(CurAmount::new(Amount::from_scaled(10_000), Currency::USD))
        );
        assert!(read(group("312", Some("??"))).is_err());
        assert!(read(group("999", None)).is_err());
    }

    #[test]
    fn a_damaged_currency_fails_the_read_of_turnovers() {
        let sums = TurnoverSums {
            dr: 10_000,
            dr_in_currency: 10_000,
            ..TurnoverSums::default()
        };
        let read = |key| turnover_rows(BTreeMap::from([(key, sums)]));

        let rows = read(group("312", Some("USD"))).unwrap();
        assert_eq!(
            rows[0].debit_in_currency,
            Some(CurAmount::new(Amount::from_scaled(10_000), Currency::USD))
        );
        assert!(read(group("312", Some("??"))).is_err());
    }
}
