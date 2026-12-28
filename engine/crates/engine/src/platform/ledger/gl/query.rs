//! The queries of the entries and the rows they return.

use super::*;

/// A stored entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredGlEntry {
    pub id: i64,
    pub recorder_id: Id,
    /// The organization of the entry (`led_core_gl_entries.org_id`; the rule
    /// `engine.entry_org_is_recorder_org` compares it with the recorder's).
    #[serde(skip)]
    pub org: Id,
    pub line_no: i64,
    pub source: MovementSource,
    pub moment: Moment,
    #[serde(flatten)]
    pub entry: GlEntry,
}

/// A turnover of an account by the function account it belongs to
/// ([`ReadCtx::origin_turnovers`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginTurnover {
    pub account: String,
    pub sub: [Option<String>; 3],
    /// A debit turnover (with an origin) or a credit one.
    pub debit: bool,
    pub origin: EntryOrigin,
    pub amount: Amount,
}

/// Parameters of account balance/turnover queries.
///
/// ```
/// use engine::gl::AccountQuery;
/// let q = AccountQuery::new("36").by_subconto(1).sub(0, "counterparty-id");
/// assert_eq!(q.group_by_subconto, 1);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AccountQuery {
    /// Account code; sub-accounts are included. Empty = all accounts.
    pub account: String,
    /// Group results by the first N subconto (0..=3).
    pub group_by_subconto: usize,
    /// Filter by subconto values (position 0..=2).
    pub sub_filter: [Option<String>; 3],
    /// Group by currency as well.
    pub by_currency: bool,
    /// Entries with these sources are not counted (e.g. a closing step's own entries).
    pub exclude_sources: Vec<String>,
    /// When not empty, only entries with one of these sources are counted, e.g. the
    /// exchange differences of the `fx` step for line 3410 of the cash flow statement.
    pub sources: Vec<String>,
}

/// An account with the value of its **first** subconto, narrowed by the second and third if needed.
/// A bounded read of an account takes it ([`ReadCtx::account_net_of`]) to read the entries of one
/// object of the account rather than all of the account's entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubcontoKey {
    account: String,
    subs: [Option<String>; 3],
}

impl SubcontoKey {
    /// The account `account` (its sub-accounts included) with the first subconto `sub1`.
    pub fn new(account: &str, sub1: impl ToString) -> Self {
        SubcontoKey {
            account: account.to_string(),
            subs: [Some(sub1.to_string()), None, None],
        }
    }

    /// Narrows the key by the second subconto.
    pub fn sub2(mut self, value: impl ToString) -> Self {
        self.subs[1] = Some(value.to_string());
        self
    }

    /// Narrows the key by the third subconto.
    pub fn sub3(mut self, value: impl ToString) -> Self {
        self.subs[2] = Some(value.to_string());
        self
    }

    /// The query of the key.
    pub fn query(&self) -> AccountQuery {
        AccountQuery {
            sub_filter: self.subs.clone(),
            ..AccountQuery::new(&self.account)
        }
    }
}

impl AccountQuery {
    pub fn new(account: &str) -> Self {
        AccountQuery {
            account: account.to_string(),
            ..Default::default()
        }
    }

    pub fn by_subconto(mut self, levels: usize) -> Self {
        self.group_by_subconto = levels.min(3);
        self
    }

    /// Filters subconto at position `index` (0-based).
    pub fn sub(mut self, index: usize, value: impl ToString) -> Self {
        if index < 3 {
            self.sub_filter[index] = Some(value.to_string());
        }
        self
    }

    pub fn by_currency(mut self) -> Self {
        self.by_currency = true;
        self
    }

    /// Leaves out entries with this `source`.
    pub fn exclude_source(mut self, source: &str) -> Self {
        self.exclude_sources.push(source.to_string());
        self
    }

    /// Counts only entries with this `source` (may be called several times: any of them).
    pub fn only_source(mut self, source: &str) -> Self {
        self.sources.push(source.to_string());
        self
    }
}

/// The «Деталізація» setting of a report by subconto (1C «Детализация по субконто»): the subconto
/// kinds in the order of the report levels. For every leaf account it gives the positions of the
/// kinds the account has (in that order, skipping the others), the subconto key of a level and the
/// level from which only turnovers are shown (the first turnover-only kind).
///
/// ```
/// use engine::gl::SubcontoDetail;
/// let d = SubcontoDetail::Kinds(vec!["cash_flow_item".into(), "bank_account".into()]);
/// let subs = vec!["bank_account".to_string(), "cash_flow_item".to_string()];
/// assert_eq!(d.positions(&subs), vec![1, 0]);
/// assert_eq!(SubcontoDetail::Levels(1).positions(&subs), vec![0]);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubcontoDetail {
    /// The first N subconto of every account, in the account's own order (`bySubconto` 0–3).
    Levels(usize),
    /// The kinds in this order; an account without a kind skips it.
    Kinds(Vec<String>),
}

impl Default for SubcontoDetail {
    fn default() -> Self {
        SubcontoDetail::Levels(0)
    }
}

impl SubcontoDetail {
    /// No detail: the accounts only.
    pub fn is_empty(&self) -> bool {
        match self {
            SubcontoDetail::Levels(n) => *n == 0,
            SubcontoDetail::Kinds(k) => k.is_empty(),
        }
    }

    /// The subconto positions (0-based) of an account with the subconto kinds `kinds`, level by
    /// level.
    pub fn positions(&self, kinds: &[String]) -> Vec<usize> {
        match self {
            SubcontoDetail::Levels(n) => (0..(*n).min(kinds.len()).min(3)).collect(),
            SubcontoDetail::Kinds(list) => list
                .iter()
                .filter_map(|k| kinds.iter().position(|x| x == k))
                .filter(|p| *p < 3)
                .collect(),
        }
    }

    /// The key of the first `levels` levels of the detail: the values at `positions` in their
    /// order.
    pub fn key(
        positions: &[usize],
        levels: usize,
        sub: &[Option<String>; 3],
    ) -> [Option<String>; 3] {
        let mut out: [Option<String>; 3] = Default::default();
        for (i, p) in positions.iter().take(levels.min(3)).enumerate() {
            out[i] = sub[*p].clone();
        }
        out
    }
}

/// Balance row: per leaf account (and subconto/currency when grouped).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccBalanceRow {
    pub account: String,
    pub sub: [Option<String>; 3],
    pub currency: Option<String>,
    pub dr: Amount,
    pub cr: Amount,
    /// Net quantity (debit − credit).
    pub qty: Qty,
    /// Net amount in the row's currency (debit − credit), read through [`AccBalanceRow::cur`].
    /// A query that is not by currency has none, because amounts in different currencies are not
    /// added together.
    pub(super) in_currency: Option<CurAmount>,
}

impl AccBalanceRow {
    /// Net balance (debit − credit).
    pub fn net(&self) -> Amount {
        self.dr - self.cr
    }

    /// The row's net amount in its currency, typed (`None` if the row has no currency: the query is
    /// not by currency ([`AccountQuery::by_currency`]), or the account is in hryvnias). A currency
    /// amount exists only with its currency, so a row that groups several currencies has none.
    pub fn cur(&self) -> Option<CurAmount> {
        self.in_currency
    }

    /// The net amount in a currency over the `rows` of a query by currency: the sum of the rows
    /// that have one ([`AccBalanceRow::cur`]), or `None` if none does. Rows in different currencies
    /// are an error («Не можна додати суми в USD і EUR»): their amounts do not add up to one
    /// number.
    pub fn cur_total<'r>(
        rows: impl IntoIterator<Item = &'r AccBalanceRow>,
    ) -> std::result::Result<Option<CurAmount>, kernel::KernelError> {
        rows.into_iter().filter_map(AccBalanceRow::cur).try_fold(
            None,
            |sum: Option<CurAmount>, c| match sum {
                None => Ok(Some(c)),
                Some(s) => s.checked_add(c).map(Some),
            },
        )
    }
}

/// The amount (scaled) in the currency of a group of a query: none if the group has no currency (the
/// query is not by currency, or the account is in hryvnias). A stored code that is not a currency
/// is an error, never a row without its amount.
pub(super) fn amount_in_currency(currency: Option<&str>, scaled: i64) -> Result<Option<CurAmount>> {
    let Some(code) = currency else {
        return Ok(None);
    };
    let currency = Currency::parse(code)
        .map_err(|e| Error::internal(format!("валюта проводок «{code}»: {e}")))?;
    Ok(Some(CurAmount::new(Amount::from_scaled(scaled), currency)))
}

impl AccTurnoverRow {
    /// The debit turnover in the row currency, typed ([`AccBalanceRow::cur`]).
    pub fn cur_debit(&self) -> Option<CurAmount> {
        self.debit_in_currency
    }

    /// The credit turnover in the row currency, typed.
    pub fn cur_credit(&self) -> Option<CurAmount> {
        self.credit_in_currency
    }
}

/// Turnover row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccTurnoverRow {
    pub account: String,
    pub sub: [Option<String>; 3],
    pub currency: Option<String>,
    pub dr: Amount,
    pub cr: Amount,
    pub qty_dr: Qty,
    pub qty_cr: Qty,
    /// The turnovers in the row currency: read only through [`AccTurnoverRow::cur_debit`] /
    /// [`AccTurnoverRow::cur_credit`]; none for a query not by currency (as [`AccBalanceRow::cur`]).
    pub(super) debit_in_currency: Option<CurAmount>,
    pub(super) credit_in_currency: Option<CurAmount>,
}

/// Turnover of an account against a corresponding account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CorrRow {
    /// Leaf account within the queried account.
    pub account: String,
    /// Corresponding account (other side of the entry; empty for single-sided entries).
    pub corr: String,
    /// Debit turnover of `account` against credit of `corr`.
    pub dr: Amount,
    /// Credit turnover of `account` against debit of `corr`.
    pub cr: Amount,
}

/// Filter of entry lists.
#[derive(Debug, Clone, Default)]
pub struct EntryQuery {
    pub org: Option<Id>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    /// Entries where this account (with sub-accounts) is on either side.
    pub account: Option<String>,
    /// Subconto filter applied to the side that matches `account`.
    pub sub_filter: [Option<String>; 3],
    /// Debit account (with sub-accounts).
    pub dr: Option<String>,
    /// Credit account (with sub-accounts).
    pub cr: Option<String>,
    pub recorder: Option<Id>,
    /// Only entries with this `source` (`primary`, a calculator or closing step code).
    pub source: Option<MovementSource>,
    /// Only entries with one of these sources (combined with `source` when both are set).
    pub sources: Vec<String>,
    /// Entries with these sources are left out.
    pub exclude_sources: Vec<String>,
    /// Only the entries with these ids: the sides that a read by analytics found
    /// ([`ReadCtx::analytic_sides`], «Картка аналітики»). The card reads its entries by the table's
    /// key instead of filtering the period's entries.
    pub ids: Option<Vec<i64>>,
    pub limit: Option<i64>,
}

/// Turnovers of an account against corresponding accounts, with the subconto of **both** sides and
/// the source (`ReadCtx::corr_turnovers_by_subconto`). Used by the cash flow statement (Ф3: cash
/// accounts by `cash_flow_item` against the other side) and by any report that needs "who paid what
/// for which article".
///
/// ```
/// use engine::gl::CorrQuery;
/// let q = CorrQuery::new("31", "2026-01-01".parse().unwrap(), "2026-03-31".parse().unwrap())
///     .by_subconto(2)
///     .corr("36")
///     .by_corr_subconto(1)
///     .only_source("primary");
/// assert_eq!(q.group_by_corr_subconto, 1);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorrQuery {
    /// Own account (with sub-accounts).
    pub account: String,
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// Corresponding account filter (with sub-accounts); `None`: any account.
    pub corr: Option<String>,
    /// Filter on the own side's subconto (positions 0..=2).
    pub sub_filter: [Option<String>; 3],
    /// Filter of the corresponding side subconto.
    pub corr_sub_filter: [Option<String>; 3],
    /// Group by the first N subconto of the own side (0..=3).
    pub group_by_subconto: usize,
    /// Group by the first N subconto of the corresponding side (0..=3).
    pub group_by_corr_subconto: usize,
    /// Keep the source of entries as a grouping key.
    pub by_source: bool,
    /// Only these sources (empty — all).
    pub sources: Vec<String>,
    /// Leave out these sources.
    pub exclude_sources: Vec<String>,
    /// Group by day or month of the entry date ([`CorrDetailRow::period`]); `None`: the whole range
    /// in one group.
    pub periodicity: Periodicity,
    /// Keep the recorder (document) of entries as a grouping key ([`CorrDetailRow::recorder`]).
    pub by_recorder: bool,
    /// Keep the own side's cost object and set as a grouping key ([`CorrDetailRow::side`]), for the
    /// reads of the closing steps.
    pub by_side: bool,
}

impl CorrQuery {
    pub fn new(account: &str, from: NaiveDate, to: NaiveDate) -> Self {
        CorrQuery {
            account: account.to_string(),
            from,
            to,
            corr: None,
            sub_filter: Default::default(),
            corr_sub_filter: Default::default(),
            group_by_subconto: 0,
            group_by_corr_subconto: 0,
            by_source: false,
            sources: Vec::new(),
            exclude_sources: Vec::new(),
            periodicity: Periodicity::None,
            by_recorder: false,
            by_side: false,
        }
    }
    /// Also groups the turnovers by the own side: its cost object and set ([`CorrDetailRow::side`];
    /// [`CorrQuery::by_subconto`] groups by the slots).
    pub fn by_side(mut self) -> Self {
        self.by_side = true;
        self
    }
    /// Groups the turnovers by day or month (journal-orders by dates, the general ledger).
    pub fn periodicity(mut self, periodicity: Periodicity) -> Self {
        self.periodicity = periodicity;
        self
    }
    /// Groups the turnovers by the recorder document (Відомість 3.3: by incoming document).
    pub fn by_recorder(mut self) -> Self {
        self.by_recorder = true;
        self
    }
    pub fn corr(mut self, account: &str) -> Self {
        self.corr = Some(account.to_string());
        self
    }
    pub fn by_subconto(mut self, levels: usize) -> Self {
        self.group_by_subconto = levels.min(3);
        self
    }
    pub fn by_corr_subconto(mut self, levels: usize) -> Self {
        self.group_by_corr_subconto = levels.min(3);
        self
    }
    pub fn sub(mut self, index: usize, value: impl ToString) -> Self {
        if index < 3 {
            self.sub_filter[index] = Some(value.to_string());
        }
        self
    }
    pub fn corr_sub(mut self, index: usize, value: impl ToString) -> Self {
        if index < 3 {
            self.corr_sub_filter[index] = Some(value.to_string());
        }
        self
    }
    pub fn by_source(mut self) -> Self {
        self.by_source = true;
        self
    }
    pub fn only_source(mut self, source: &str) -> Self {
        self.sources.push(source.to_string());
        self
    }
    pub fn exclude_source(mut self, source: &str) -> Self {
        self.exclude_sources.push(source.to_string());
        self
    }
}

/// A row of [`ReadCtx::corr_turnovers_by_subconto`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CorrDetailRow {
    /// Leaf account within the queried account.
    pub account: String,
    /// Own subconto (positions beyond `group_by_subconto` are empty).
    pub sub: [Option<String>; 3],
    /// Corresponding leaf account (empty for single-sided entries).
    pub corr: String,
    /// Subconto of the corresponding side (empty beyond `group_by_corr_subconto`).
    pub corr_sub: [Option<String>; 3],
    /// Source of the entries when `by_source`, otherwise `None`.
    pub source: Option<MovementSource>,
    /// First day of the period (day or month) with [`CorrQuery::periodicity`], else `None`.
    pub period: Option<NaiveDate>,
    /// Recorder of the entries with [`CorrQuery::by_recorder`], else `None`.
    pub recorder: Option<Id>,
    /// Debit turnover of `account` against credit of `corr` (negative for red storno).
    pub dr: Amount,
    /// Credit turnover of `account` against debit of `corr` (negative for red storno).
    pub cr: Amount,
    /// The own side's cost object with [`CorrQuery::by_side`], else `None`.
    pub carrier: Option<Id>,
    /// The own side's set with [`CorrQuery::by_side`], else none.
    #[serde(skip)]
    pub dims: CarriedDims,
}

impl CorrDetailRow {
    /// The own side as read: its slots (as far as grouped), cost object and set.
    pub fn side(&self) -> CarriedSide {
        CarriedSide::new(self.sub.clone(), self.carrier, self.dims)
    }
}
