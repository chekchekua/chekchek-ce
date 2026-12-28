//! General ledger: double entries (`led_core_gl_entries`) and account virtual tables.
//!
//! Queries by an account include all its sub-accounts (`"36"` → 361, 362, 363), resolved by the
//! `parent_code` tree. Balances are presented by account kind: active and passive accounts are
//! collapsed (net on the debit side when positive, on the credit side when negative);
//! active-passive accounts are *expanded* by the full subconto (and currency) detail, so a
//! debtor and a creditor of the same account appear on different sides.

mod query;
mod reads;

use query::amount_in_currency;
pub use query::{
    AccBalanceRow, AccTurnoverRow, AccountQuery, CorrDetailRow, CorrQuery, CorrRow, EntryQuery,
    OriginTurnover, StoredGlEntry, SubcontoDetail, SubcontoKey,
};
pub(in crate::platform::ledger) use reads::source_conds;
pub use reads::split_balance;
pub(crate) use reads::{GroupKey, balance_rows, codes_under, split_scaled};

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use chrono::NaiveDate;
use kernel::{Amount, CurAmount, Currency, Id, Moment, MomentBound, Qty};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::ctx::{ReadCtx, WriteCtx};
use crate::error::{Error, Result};
use crate::platform::analytics::DimSetKey;
use crate::platform::integrity::LockedRow;
use crate::platform::ledger::accounts::{AccountKind, Chart};
use crate::platform::ledger::columns::{BookColumns, GlEntryRow};
use crate::platform::ledger::folds::Folds;
use crate::platform::ledger::registers::{Periodicity, Recorder, SqlParams};
use crate::platform::ledger::source::MovementSource;
use crate::platform::sql;
use crate::platform::typed::Account;
use crate::typed::{AnyDocRef, AnyItemRef};

pub use super::carried::{
    CarriedDims, CarriedSide, SideBalanceRow, SideRead, allocate_table_regulated, regulated_groups,
    split_by_rows, split_regulated, split_regulated_by,
};

/// A double entry produced by posting.
///
/// The accounts on its sides are [`Account`]s, made with the typed entry of the chart
/// ([`acc::entry`](crate::acc::entry) with constants, [`Side::by_kind`](crate::acc::Side::by_kind)
/// for an account read from data) or with [`GlEntry::between`] from two accounts. The JSON and the
/// columns keep the account code.
///
/// ```
/// use engine::gl::GlEntry;
/// use kernel::{Amount, Id};
/// let (cp, contract) = (Id::new(), Id::new());
/// let e = GlEntry::new("361", "702", Amount::from_int(1200))
///     .dr_subs([cp, contract])
///     .content("Реалізація товарів");
/// assert_eq!(e.dr_sub[1].as_deref(), Some(contract.to_string().as_str()));
/// ```
///
/// A side on a currency account carries its amount in the currency ([`GlEntry::dr_cur`]): a
/// [`CurAmount`], so the currency never parts from its amount. JSON keeps the keys `drCurrency`,
/// `drCurAmount`, `crCurrency`, `crCurAmount` (`null` without a currency).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlEntry {
    /// Debit account (empty only for a credit-only off-balance entry).
    pub dr: Account,
    /// Credit account (empty only for a debit-only off-balance entry).
    pub cr: Account,
    pub amount: Amount,
    pub dr_sub: [Option<String>; 3],
    pub cr_sub: [Option<String>; 3],
    pub dr_qty: Option<Qty>,
    pub cr_qty: Option<Qty>,
    /// The debit amount in the currency of a currency account. A zero currency amount marks an
    /// exchange difference: only hryvnias move, but the currency is named.
    pub dr_cur: Option<CurAmount>,
    /// The amount in the currency on the credit; see [`GlEntry::dr_cur`].
    pub cr_cur: Option<CurAmount>,
    /// A currency code read from data that is not an ISO 4217 code ([`GlEntry::invalid_currency`]):
    /// [`check_entry`] rejects the entry with it rather than keeping a currency that does not
    /// exist.
    invalid_currency: Option<String>,
    pub content: String,
    /// 0 = assigned automatically.
    pub line_no: i64,
    /// Moment override (calculators, closing); defaults to the recorder's moment.
    pub moment: Option<Moment>,
    /// A source other than `primary` for a document's own entry, set with [`GlEntry::source`].
    /// `None` means the writer's source (`primary` for a document).
    pub source: Option<MovementSource>,
    /// The account (with its subconto) that an amount of an expense by element belongs to: the
    /// function account the writer named, which the core replaced with a class 8 account (the
    /// transformation on the ledger write path, [`super::transform`]). It is kept with the entry,
    /// so the closing writes the amount off to that account. `None` for an ordinary entry.
    pub origin: Option<EntryOrigin>,
    /// The subject of the amount's explanation ([`GlEntry::explains`],
    /// `led_core_gl_entries.explain_subject`): the document cell the posting took the amount from
    /// (`field:taxes/3/pdfo`). It is not part of the digest in the journal of movements.
    pub explains: Option<String>,
    /// The code of the class 8 sub-account implied by the nature of the amount, which takes
    /// precedence over the resource it is credited to (a bonus accrual: 812; the ESV part of a
    /// vacation provision: 821). Only the accounting core sets and reads it (`GlEntry::element`,
    /// `GlEntry::element_hint` of `engine::costs`). It is a hint of the write path and is not
    /// stored: the class 8 entry that the core writes instead carries the sub-account itself.
    pub(crate) element_hint: Option<&'static str>,
    /// 🎯 The cost object of the debit: an item of `analytic_object`, allowed only on an account of
    /// the ceiling Р (`engine.analytics_ceiling`, `accounting::analytics::ceiling`). `None` if
    /// there is none.
    pub dr_carrier: Option<Id>,
    /// The cost object of the credit; see [`GlEntry::dr_carrier`].
    pub cr_carrier: Option<Id>,
    /// The entry kind ([`EntryKind`]); `None` for an ordinary entry.
    pub kind: Option<EntryKind>,
    /// The dimension set keys of the debit and the credit. Only the core builds them, never a
    /// module; they are kept so that rewriting a stored entry preserves them.
    pub(crate) dr_dims: Option<DimSetKey>,
    pub(crate) cr_dims: Option<DimSetKey>,
    /// Decomposition hints for the two sides: the analytics values that the writer and the document
    /// give each side, which the write path resolves into the slots, the cost object and the set
    /// ([`crate::analytics::resolve`]). Like `element_hint`, they are never stored as such.
    pub(crate) hints: SideHints,
}

/// Decomposition hints for the two sides of an entry ([`GlEntry::from_line`],
/// [`GlEntry::dr_analytics`], [`GlEntry::dr_by_kind`]): neither stored nor serialized.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SideHints {
    /// The document row the entry comes from; `None` for the header.
    pub(crate) line: Option<crate::analytics::LineRef>,
    /// The debit and credit values the writer gives (they override the document's).
    pub(crate) dr: crate::analytics::Analytics,
    pub(crate) cr: crate::analytics::Analytics,
    /// The paths of the document's analytics blocks in which a side's values were entered
    /// (`engine.analytics_required` is checked only if there is one).
    pub(crate) dr_block: Option<String>,
    pub(crate) cr_block: Option<String>,
    /// The values and the block of the function account in `origin` (the replaced account of a
    /// prior-year correction; its cost object goes to `origin_carrier`).
    pub(crate) origin: crate::analytics::Analytics,
    pub(crate) origin_block: Option<String>,
    /// A value's kind code that is not the code of any analytic type: the write rejects the entry
    /// with it (a bug in the program, never the accountant's error).
    pub(crate) invalid_kind: Option<String>,
    /// The accounts into whose slots the values of the subconto kinds were placed (when given): the
    /// write rejects an entry whose account changed afterwards, because its slots would belong to
    /// another account.
    pub(crate) dr_placed: Option<String>,
    pub(crate) cr_placed: Option<String>,
    /// The part of «Розподілити рядок» that the entry was written for (`analytics::split::expand`):
    /// its values replace those of the row's block (`doc::attach_blocks`).
    pub(crate) part: Option<crate::platform::analytics::split::PartHint>,
    /// П3 ([`GlEntry::dr_cost_object`]): the debit takes the values derived from its cost object by
    /// the rules and `analytics_derived` at the entry date; the write path resolves them into its
    /// set.
    pub(crate) dr_derived: bool,
    /// П3 on the credit ([`GlEntry::cr_cost_object`]).
    pub(crate) cr_derived: bool,
}

/// Step 1 of the decomposition, run as soon as the values are given ([`resolve::fill_slots`]): a
/// value of a subconto kind of `account` fills its slot, and the others stay in `hints` until the
/// write (the cost object, the set). So an entry never holds a value of a slot that has not been
/// placed: a posting that reads an entry's slots before its write reads the slots that will be
/// written.
///
/// [`resolve::fill_slots`]: crate::platform::analytics::resolve::fill_slots
pub(crate) fn place(
    chart: &crate::platform::ledger::accounts::Chart,
    account: &str,
    given: crate::analytics::Analytics,
    hints: &mut crate::analytics::Analytics,
    slots: &mut [Option<String>; 3],
    placed: &mut Option<String>,
) {
    let values = given.over(hints);
    let left = crate::platform::analytics::resolve::fill_slots(chart, account, &values, slots);
    *hints = crate::analytics::Analytics::of_left(left);
    // Keep the account of the first placement: a later one (the document's blocks, `attach_blocks`)
    // on an account changed since then must not hide the change from the write.
    placed.get_or_insert_with(|| account.to_string());
}

/// The kind of an entry (`led_core_gl_entries.entry_kind`). The column has no `CHECK`: this list
/// and the write-time rule guard it ([`check_entry`]), and an unknown stored value is rejected on
/// reading. A kind added after epoch 9 is an additive change: the rows without it keep their
/// `NULL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EntryKind {
    /// The internal turnover of 23 or 24 between keys: Дт 23 [object A] Кт 23 [the pool] when a
    /// closing step allocates costs, or Дт 23 [Б] Кт 23 [А] when a document transfers costs between
    /// objects. The trial balance turnovers by account, «Обороти за об'єктами витрат» and the
    /// overhead allocation base leave it out. Both sides are the same account, 23 or 24, with
    /// different keys.
    Allocation,
    /// A correction of a prior-year error (НП(С)БО 6 п. 4; Інструкція № 291, рах. 44 —
    /// «кореспонденцією рахунку 44 … з рахунками бухгалтерського обліку відповідних об'єктів класів
    /// 1-6»): one side is 44x, the other an account of classes 1–6. It is written by an accounting
    /// note (a manual operation). The 44 side keeps the replaced prior-year account (class 7 or 9),
    /// with its analytics and cost object, in `origin_*`.
    PriorYearCorrection,
}

impl EntryKind {
    /// The stored code.
    pub const fn code(self) -> &'static str {
        match self {
            EntryKind::Allocation => "ALLOCATION",
            EntryKind::PriorYearCorrection => "PRIOR_YEAR_CORRECTION",
        }
    }

    /// The kind for a stored code (`None` if it is not in the list).
    pub fn of_code(code: &str) -> Option<Self> {
        match code {
            "ALLOCATION" => Some(EntryKind::Allocation),
            "PRIOR_YEAR_CORRECTION" => Some(EntryKind::PriorYearCorrection),
            _ => None,
        }
    }
}

impl rusqlite::ToSql for EntryKind {
    fn to_sql(&self) -> rusqlite::Result<rusqlite::types::ToSqlOutput<'_>> {
        Ok(rusqlite::types::ToSqlOutput::from(self.code()))
    }
}

impl rusqlite::types::FromSql for EntryKind {
    fn column_result(value: rusqlite::types::ValueRef<'_>) -> rusqlite::types::FromSqlResult<Self> {
        let code = value.as_str()?;
        EntryKind::of_code(code).ok_or_else(|| {
            rusqlite::types::FromSqlError::Other(format!("невідомий вид проводки «{code}»").into())
        })
    }
}

/// The JSON of a [`GlEntry`]: the keys and their order as when the currency and its amount were
/// two fields of each side (`drCurrency`, `drCurAmount`, …).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GlEntryOut<'a> {
    dr: &'a str,
    cr: &'a str,
    amount: Amount,
    dr_sub: &'a [Option<String>; 3],
    cr_sub: &'a [Option<String>; 3],
    dr_qty: Option<Qty>,
    cr_qty: Option<Qty>,
    dr_currency: Option<Currency>,
    dr_cur_amount: Option<Amount>,
    cr_currency: Option<Currency>,
    cr_cur_amount: Option<Amount>,
    content: &'a str,
    line_no: i64,
    moment: Option<Moment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: &'a Option<MovementSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    origin: &'a Option<EntryOrigin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    explains: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dr_carrier: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cr_carrier: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<EntryKind>,
}

impl Serialize for GlEntry {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        GlEntryOut {
            dr: &self.dr,
            cr: &self.cr,
            amount: self.amount,
            dr_sub: &self.dr_sub,
            cr_sub: &self.cr_sub,
            dr_qty: self.dr_qty,
            cr_qty: self.cr_qty,
            dr_currency: self.dr_cur.map(CurAmount::currency),
            dr_cur_amount: self.dr_cur.map(CurAmount::amount),
            cr_currency: self.cr_cur.map(CurAmount::currency),
            cr_cur_amount: self.cr_cur.map(CurAmount::amount),
            content: &self.content,
            line_no: self.line_no,
            moment: self.moment,
            source: &self.source,
            origin: &self.origin,
            explains: &self.explains,
            dr_carrier: self.dr_carrier,
            cr_carrier: self.cr_carrier,
            kind: self.kind,
        }
        .serialize(serializer)
    }
}

/// The JSON of a [`GlEntry`] read back ([`GlEntryOut`]).
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GlEntryIn {
    dr: String,
    cr: String,
    amount: Amount,
    dr_sub: [Option<String>; 3],
    cr_sub: [Option<String>; 3],
    dr_qty: Option<Qty>,
    cr_qty: Option<Qty>,
    dr_currency: Option<Currency>,
    dr_cur_amount: Option<Amount>,
    cr_currency: Option<Currency>,
    cr_cur_amount: Option<Amount>,
    content: String,
    line_no: i64,
    moment: Option<Moment>,
    #[serde(default)]
    source: Option<MovementSource>,
    #[serde(default)]
    origin: Option<EntryOrigin>,
    #[serde(default)]
    explains: Option<String>,
    #[serde(default)]
    dr_carrier: Option<Id>,
    #[serde(default)]
    cr_carrier: Option<Id>,
    #[serde(default)]
    kind: Option<EntryKind>,
}

/// A side's currency amount, built from its two stored parts. A currency without an amount means a
/// zero amount in that currency (an exchange difference); an amount without a currency is not a
/// currency amount at all, so it is an error rather than a guess.
fn cur_of(
    side: &str,
    currency: Option<Currency>,
    amount: Option<Amount>,
) -> std::result::Result<Option<CurAmount>, String> {
    match (currency, amount) {
        (Some(c), Some(a)) => Ok(Some(CurAmount::new(a, c))),
        (Some(c), None) => Ok(Some(CurAmount::zero(c))),
        (None, None) => Ok(None),
        (None, Some(a)) => Err(format!(
            "проводка: сума у валюті {a} на {side} без коду валюти"
        )),
    }
}

impl<'de> Deserialize<'de> for GlEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let w = GlEntryIn::deserialize(deserializer)?;
        Ok(GlEntry {
            dr: Account::stored(w.dr),
            cr: Account::stored(w.cr),
            amount: w.amount,
            dr_sub: w.dr_sub,
            cr_sub: w.cr_sub,
            dr_qty: w.dr_qty,
            cr_qty: w.cr_qty,
            dr_cur: cur_of("дебеті", w.dr_currency, w.dr_cur_amount)
                .map_err(serde::de::Error::custom)?,
            cr_cur: cur_of("кредиті", w.cr_currency, w.cr_cur_amount)
                .map_err(serde::de::Error::custom)?,
            invalid_currency: None,
            content: w.content,
            line_no: w.line_no,
            moment: w.moment,
            source: w.source,
            origin: w.origin,
            explains: w.explains,
            element_hint: None,
            dr_carrier: w.dr_carrier,
            cr_carrier: w.cr_carrier,
            kind: w.kind,
            dr_dims: None,
            cr_dims: None,
            hints: SideHints::default(),
        })
    }
}

/// The function account of an entry on class 8 ([`GlEntry::origin`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryOrigin {
    /// The function account (23, 91–94 and their sub-accounts); in JSON, its code.
    #[serde(deserialize_with = "stored_account")]
    pub account: Account,
    pub sub: [Option<String>; 3],
    /// The cost object of the function account (`origin_carrier`, only when the account is of the
    /// ceiling Р): it survives 80x → 23.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carrier: Option<Id>,
    /// The dimension set key of the function account (`origin_dims`); only the core sets it.
    #[serde(skip)]
    pub(crate) dims: Option<DimSetKey>,
}

/// An account of a JSON the engine wrote (the origin of an entry): its code read back.
fn stored_account<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Account, D::Error> {
    String::deserialize(d).map(Account::stored)
}

/// A subconto value of an entry, typed where it is made: a catalog item or a document
/// (`Subconto::from(counterparty)` of a `Ref<Counterparty>`), a code of a kind without a catalog
/// ([`Subconto::code`]), or nothing. Values of different types go into one list,
/// `.dr_subs([Subconto::from(cp), Subconto::from(contract), Subconto::NONE])`, instead of
/// identifier strings by position.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Subconto(Option<String>);

impl Subconto {
    /// No value at this position.
    pub const NONE: Subconto = Subconto(None);

    /// A code of a kind without a catalog (a currency, a period).
    pub fn code(code: impl Into<String>) -> Self {
        let code = code.into();
        Subconto((!code.is_empty()).then_some(code))
    }

    /// The stored text, or `None` if empty.
    pub fn text(&self) -> Option<&str> {
        self.0.as_deref()
    }
}

impl<T: crate::typed::Kind> From<crate::typed::Ref<T>> for Subconto {
    fn from(r: crate::typed::Ref<T>) -> Self {
        Subconto(Some(r.id().to_string()))
    }
}

impl<T: crate::typed::Kind> From<Option<crate::typed::Ref<T>>> for Subconto {
    fn from(r: Option<crate::typed::Ref<T>>) -> Self {
        Subconto(r.map(|r| r.id().to_string()))
    }
}

impl From<Id> for Subconto {
    fn from(id: Id) -> Self {
        Subconto(Some(id.to_string()))
    }
}

impl From<crate::typed::SubcontoValue> for Subconto {
    fn from(v: crate::typed::SubcontoValue) -> Self {
        Subconto::code(v.text())
    }
}

impl std::fmt::Display for Subconto {
    /// The stored text (empty for none: [`GlEntry::dr_subs`] keeps the position empty).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.0 {
            Some(text) => f.write_str(text),
            None => Ok(()),
        }
    }
}

fn subs_from<I, S>(values: I) -> [Option<String>; 3]
where
    I: IntoIterator<Item = S>,
    S: ToString,
{
    let mut out: [Option<String>; 3] = Default::default();
    for (i, v) in values.into_iter().take(3).enumerate() {
        let s = v.to_string();
        out[i] = if s.is_empty() { None } else { Some(s) };
    }
    out
}

impl GlEntry {
    /// The credit quantity when it is another one than the debit quantity: the two sides move
    /// different things (a kit put together from its parts). `None` when one number says both.
    pub fn credit_qty_apart(&self) -> Option<Qty> {
        match (self.dr_qty, self.cr_qty) {
            (Some(dr), Some(cr)) if dr != cr => Some(cr),
            (Some(_) | None, Some(_) | None) => None,
        }
    }

    /// An entry of two account codes that are not looked up in the chart. The typed entry
    /// ([`acc::entry`], [`GlEntry::between`]) replaces it; the `disallowed-methods` rule reports
    /// its calls outside the chart and the ledger. The chart checks the accounts when the entry is
    /// written ([`check_entry`]).
    ///
    /// [`acc::entry`]: crate::acc::entry
    pub fn new(dr: &str, cr: &str, amount: Amount) -> Self {
        Self::between(Account::stored(dr), Account::stored(cr), amount)
    }

    /// An entry Дт `dr` Кт `cr` for `amount` without analytics, from two accounts of the chart:
    /// constants (`acc::SALES_REVENUE.account()`) or accounts [`Account::parse`]d from data.
    pub fn between(dr: Account, cr: Account, amount: Amount) -> Self {
        GlEntry {
            dr,
            cr,
            amount,
            dr_sub: Default::default(),
            cr_sub: Default::default(),
            dr_qty: None,
            cr_qty: None,
            dr_cur: None,
            cr_cur: None,
            invalid_currency: None,
            content: String::new(),
            line_no: 0,
            moment: None,
            source: None,
            origin: None,
            explains: None,
            element_hint: None,
            dr_carrier: None,
            cr_carrier: None,
            kind: None,
            dr_dims: None,
            cr_dims: None,
            hints: SideHints::default(),
        }
    }

    /// Single-sided entry on an off-balance account (debit).
    pub fn debit_only(dr: &str, amount: Amount) -> Self {
        Self::between(Account::stored(dr), Account::NONE, amount)
    }

    /// Single-sided entry on an off-balance account (credit).
    pub fn credit_only(cr: &str, amount: Amount) -> Self {
        Self::between(Account::NONE, Account::stored(cr), amount)
    }

    /// The stored subconto of the two sides (the typed sides of [`acc::entry`]).
    ///
    /// [`acc::entry`]: crate::acc::entry
    pub(crate) fn with_subs(mut self, dr: [Option<String>; 3], cr: [Option<String>; 3]) -> Self {
        self.dr_sub = dr;
        self.cr_sub = cr;
        self
    }

    /// Debit subconto values in order (≤ 3).
    pub fn dr_subs<I, S>(mut self, values: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: ToString,
    {
        self.dr_sub = subs_from(values);
        self
    }

    /// Credit subconto values in order (≤ 3).
    pub fn cr_subs<I, S>(mut self, values: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: ToString,
    {
        self.cr_sub = subs_from(values);
        self
    }

    /// Marks the entry as coming from row `line` of a document table: for both sides, the values of
    /// that row's «Аналітика» block override the header's. Without it the entry takes the header's
    /// values. A hint of the write path, not stored.
    pub fn from_line(mut self, line: crate::analytics::LineRef) -> Self {
        self.hints.line = Some(line);
        self
    }

    /// Adds analytics values for the debit (a card's cost address, values a posting knows),
    /// overriding those already given. A value of a subconto kind of the debit account fills its
    /// slot immediately ([`place`]); the others go to the cost object or the set at the write
    /// ([`crate::analytics::resolve`]). Give the values after the account is final.
    pub fn dr_analytics(
        mut self,
        chart: &crate::platform::ledger::accounts::Chart,
        values: &crate::analytics::Analytics,
    ) -> Self {
        let h = &mut self.hints;
        place(
            chart,
            self.dr.code(),
            values.clone(),
            &mut h.dr,
            &mut self.dr_sub,
            &mut h.dr_placed,
        );
        self
    }

    /// Analytics values for the credit; see [`GlEntry::dr_analytics`].
    pub fn cr_analytics(
        mut self,
        chart: &crate::platform::ledger::accounts::Chart,
        values: &crate::analytics::Analytics,
    ) -> Self {
        let h = &mut self.hints;
        place(
            chart,
            self.cr.code(),
            values.clone(),
            &mut h.cr,
            &mut self.cr_sub,
            &mut h.cr_placed,
        );
        self
    }

    /// Debit values by the code of their kind, a subconto kind of the chart or a type of R
    /// (`.dr_by_kind(&chart, [(ExpenseItem::CODE, item), (Division::CODE, division)])`); pairs
    /// without a value are left out. A module passes what it knows, whichever account the
    /// accountant chose: a value of a subconto kind of the account fills its slot immediately
    /// ([`place`]), and a value of R goes to the cost object or the set at the write. The write
    /// rejects a code that is not the code of a type (an error in the program). Give the values
    /// after the account is final.
    pub fn dr_by_kind<'k>(
        self,
        chart: &crate::platform::ledger::accounts::Chart,
        values: impl IntoIterator<Item = impl crate::analytics::doc::KindValue<'k>>,
    ) -> Self {
        match crate::analytics::Analytics::of(values) {
            Ok(v) => self.dr_analytics(chart, &v),
            Err(e) => {
                let mut s = self;
                s.hints.invalid_kind = Some(e.to_string());
                s
            }
        }
    }

    /// Credit values by the code of their kind; see [`GlEntry::dr_by_kind`].
    pub fn cr_by_kind<'k>(
        self,
        chart: &crate::platform::ledger::accounts::Chart,
        values: impl IntoIterator<Item = impl crate::analytics::doc::KindValue<'k>>,
    ) -> Self {
        match crate::analytics::Analytics::of(values) {
            Ok(v) => self.cr_analytics(chart, &v),
            Err(e) => {
                let mut s = self;
                s.hints.invalid_kind = Some(e.to_string());
                s
            }
        }
    }

    /// Takes the debit of a costing request as resolved when the request was written (its slots,
    /// cost object and set), so that the calculator writes the issue to the request's debit account
    /// without knowing the document or the rules.
    pub fn dr_resolved_of(mut self, request: &crate::CostingRequest) -> Self {
        self.dr_sub = request.dr_sub.clone();
        self.dr_carrier = request.dr_carrier;
        self.dr_dims = request.dr_dims;
        self
    }

    /// Analytics values for both sides ([`GlEntry::dr_analytics`]).
    pub fn analytics(
        self,
        chart: &crate::platform::ledger::accounts::Chart,
        values: &crate::analytics::Analytics,
    ) -> Self {
        self.dr_analytics(chart, values).cr_analytics(chart, values)
    }

    /// The values of analytics the writer gave the debit (before the write resolves them).
    pub fn dr_values(&self) -> &crate::analytics::Analytics {
        &self.hints.dr
    }

    /// The values of analytics the writer gave the credit.
    pub fn cr_values(&self) -> &crate::analytics::Analytics {
        &self.hints.cr
    }

    pub fn dr_qty(mut self, qty: Qty) -> Self {
        self.dr_qty = Some(qty);
        self
    }

    pub fn cr_qty(mut self, qty: Qty) -> Self {
        self.cr_qty = Some(qty);
        self
    }

    /// The amount in the currency of the debit (a currency account):
    /// `.dr_cur(CurAmount::new(amount, Currency::USD))`; a zero amount names the currency of an
    /// exchange difference.
    pub fn dr_cur(mut self, cur: CurAmount) -> Self {
        self.dr_cur = Some(cur);
        self
    }

    /// The amount in the currency of the credit; see [`GlEntry::dr_cur`].
    pub fn cr_cur(mut self, cur: CurAmount) -> Self {
        self.cr_cur = Some(cur);
        self
    }

    /// Sets the debit currency from a code read from data (a cash desk, a contract; the catalog
    /// `currency` does not check its codes): `.dr_cur_read(Currency::parse(code), x)`. With an ISO
    /// 4217 currency it acts like [`GlEntry::dr_cur`]; any other code makes the entry invalid, and
    /// [`check_entry`] rejects it naming the code ([`GlEntry::invalid_currency`]).
    pub fn dr_cur_read(
        self,
        currency: std::result::Result<Currency, kernel::ValueError>,
        amount: Amount,
    ) -> Self {
        match currency {
            Ok(c) => self.dr_cur(CurAmount::new(amount, c)),
            Err(e) => self.invalid_currency(e.input()),
        }
    }

    /// The credit in the currency of a code read from the data; see [`GlEntry::dr_cur_read`].
    pub fn cr_cur_read(
        self,
        currency: std::result::Result<Currency, kernel::ValueError>,
        amount: Amount,
    ) -> Self {
        match currency {
            Ok(c) => self.cr_cur(CurAmount::new(amount, c)),
            Err(e) => self.invalid_currency(e.input()),
        }
    }

    /// A side whose currency code (read from data) is not in ISO 4217: the entry is invalid, and
    /// [`check_entry`] rejects it naming `code` rather than keeping a currency that does not exist.
    pub fn invalid_currency(mut self, code: &str) -> Self {
        self.invalid_currency = Some(code.to_string());
        self
    }

    /// The currency code of the debit (`"USD"`), as the field `dr_currency` gave it before
    /// [`GlEntry::dr_cur`]: for the code not yet moved to [`CurAmount`].
    pub fn dr_currency_code(&self) -> Option<String> {
        self.dr_cur.map(|c| c.currency().to_string())
    }

    /// The currency code of the credit; see [`GlEntry::dr_currency_code`].
    pub fn cr_currency_code(&self) -> Option<String> {
        self.cr_cur.map(|c| c.currency().to_string())
    }

    /// The debit amount in the currency, as a number without the currency (see
    /// [`GlEntry::dr_cur`]).
    pub fn dr_cur_amount(&self) -> Option<Amount> {
        self.dr_cur.map(CurAmount::amount)
    }

    /// The credit amount in the currency, as a number; see [`GlEntry::dr_cur_amount`].
    pub fn cr_cur_amount(&self) -> Option<Amount> {
        self.cr_cur.map(CurAmount::amount)
    }

    /// Removes the currency from the debit (for the entry that the core writes instead on a hryvnia
    /// account).
    pub fn without_dr_cur(mut self) -> Self {
        self.dr_cur = None;
        self
    }

    /// Removes the currency from the credit; see [`GlEntry::without_dr_cur`].
    pub fn without_cr_cur(mut self) -> Self {
        self.cr_cur = None;
        self
    }

    pub fn content(mut self, content: impl Into<String>) -> Self {
        self.content = content.into();
        self
    }

    /// Marks an entry of a document's own posting with a source other than `primary`, so that
    /// reports and financial statements can tell it from the main entry, as they tell closing steps
    /// apart (`AccountQuery::only_source`, `CorrQuery::exclude_source`). The entry still belongs to
    /// the document: it is removed and rewritten with the document's other movements. Only a
    /// document's posting may set it, and never to the code of a calculator, whose rows are the
    /// calculator's alone (the exchange differences of `fx_settlement`). Calculators and closing
    /// steps write under their own code. The code consists of lowercase Latin letters, digits and
    /// `_`.
    pub fn source(mut self, code: &str) -> Self {
        self.source = Some(code.into());
        self
    }

    /// A work-in-progress turnover between its keys, Дт 23 [one object, division, product] Кт 23
    /// [another]: sets the kind [`EntryKind::Allocation`] when both sides are the same account. The
    /// trial balance turnovers by account leave such an entry out, and without the kind it is
    /// rejected (`engine.allocation_kind`). An entry between two different accounts stays ordinary.
    pub fn internal_turnover(mut self) -> Self {
        if !self.dr.is_empty() && self.dr == self.cr {
            self.kind = Some(EntryKind::Allocation);
        }
        self
    }

    /// The function account an entry on class 8 belongs to ([`GlEntry::origin`]).
    pub fn origin(mut self, account: &str, sub: [Option<String>; 3]) -> Self {
        self.origin = Some(EntryOrigin {
            account: Account::stored(account),
            sub,
            carrier: None,
            dims: None,
        });
        self
    }

    /// Sets the subject whose explanation says how the amount was computed: a document posting
    /// names the cell it took the amount from (`Subject::cell("taxes", 3, "pdfo").to_string()`).
    /// The entries that the core writes instead of this one (the class 8 scheme) keep it.
    pub fn explains(mut self, subject: impl Into<String>) -> Self {
        self.explains = Some(subject.into());
        self
    }

    pub fn line(mut self, line_no: i64) -> Self {
        self.line_no = line_no;
        self
    }

    pub fn at(mut self, moment: Moment) -> Self {
        self.moment = Some(moment);
        self
    }

    /// Whether the entry is empty: zero amount, no quantity and no currency amount.
    pub fn is_empty(&self) -> bool {
        self.amount.is_zero()
            && self.dr_qty.is_none_or(Qty::is_zero)
            && self.cr_qty.is_none_or(Qty::is_zero)
            && self.dr_cur.is_none_or(CurAmount::is_zero)
            && self.cr_cur.is_none_or(CurAmount::is_zero)
            && self.invalid_currency.is_none()
    }
}

/// The rank of an entry's or movement's source in a document's order: 0 for the document's own
/// (`primary`), `i + 1` for the closing step at place `i` of [`crate::App::closing_steps`] (sorted
/// by `order`), and after the steps for any other source (a calculator). So the entries of
/// «Закриття місяця» read in step order (the closing of 901 to 791 after the steps that debit 901),
/// not by the text of their codes.
pub(crate) fn source_rank_of(app: &crate::App, source: &str) -> usize {
    if source == "primary" {
        return 0;
    }
    let steps = app.closing_steps();
    match steps.iter().position(|s| s.code() == source) {
        Some(i) => i + 1,
        None => steps.len() + 1,
    }
}

/// Sorts every run of `same` neighbouring rows (one moment of one recorder; the rows are read in
/// that order) by `rank`, keeping the order within a rank (the sort is stable).
pub(crate) fn in_step_order<T>(
    rows: &mut [T],
    same: impl Fn(&T, &T) -> bool,
    rank: impl Fn(&T) -> usize,
) {
    let mut i = 0;
    while i < rows.len() {
        let mut j = i + 1;
        while j < rows.len() && same(&rows[i], &rows[j]) {
            j += 1;
        }
        rows[i..j].sort_by_key(&rank);
        i = j;
    }
}

/// The positions of a GL entry's columns in a row read with the `SELECT` generated from its
/// declaration ([`GlEntryRow`], [`crate::platform::ledger::columns::column_at`]), computed at
/// compile time. The readers of the ledger module also name the columns through them
/// ([`name`](at::name)), because a hand-written list of columns drifts (`book-column-lists`).
pub(super) mod at {
    use crate::platform::ledger::columns::{BookColumns, GlEntryRow, column_at};

    /// The name of the column at `place`.
    pub fn name(place: usize) -> &'static str {
        <GlEntryRow<'static> as BookColumns>::COLUMNS[place].name
    }

    const fn at(name: &str) -> usize {
        column_at(<GlEntryRow<'static> as BookColumns>::COLUMNS, name)
    }

    pub const ID: usize = at("id");
    pub const RECORDER: usize = at("recorder_id");
    pub const LINE_NO: usize = at("line_no");
    pub const SOURCE: usize = at("source");
    pub const ORG: usize = at("org_id");
    pub const DATE: usize = at("date");
    pub const SEQ: usize = at("seq");
    pub const DR: usize = at("dr_account");
    pub const CR: usize = at("cr_account");
    pub const AMOUNT: usize = at("amount");
    pub const DR_SUB: [usize; 3] = [at("dr_sub1"), at("dr_sub2"), at("dr_sub3")];
    pub const CR_SUB: [usize; 3] = [at("cr_sub1"), at("cr_sub2"), at("cr_sub3")];
    pub const DR_QTY: usize = at("dr_qty");
    pub const CR_QTY: usize = at("cr_qty");
    /// The currency of a side and its amount.
    pub const DR_CUR: (usize, usize) = (at("dr_currency"), at("dr_cur_amount"));
    pub const CR_CUR: (usize, usize) = (at("cr_currency"), at("cr_cur_amount"));
    pub const CONTENT: usize = at("content");
    pub const ORIGIN: usize = at("origin_account");
    pub const ORIGIN_SUB: [usize; 3] = [at("origin_sub1"), at("origin_sub2"), at("origin_sub3")];
    pub const EXPLAINS: usize = at("explain_subject");
    pub const DR_CARRIER: usize = at("dr_carrier");
    pub const CR_CARRIER: usize = at("cr_carrier");
    pub const ORIGIN_CARRIER: usize = at("origin_carrier");
    pub const DR_DIMS: usize = at("dr_dims");
    pub const CR_DIMS: usize = at("cr_dims");
    pub const ORIGIN_DIMS: usize = at("origin_dims");
    pub const KIND: usize = at("entry_kind");
}

/// The details (and key) of the finding that an entry rule reports at write time
/// ([`super::entry_rules`]): the entry's line, its source and the sides the problem is on.
#[derive(Serialize)]
struct EntryProblemDetails<'a> {
    line: i64,
    source: &'a MovementSource,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    sides: &'a [String],
}

/// The entries of `org` dated within `[from, to]` (`None`: open) whose kind a rule of the chart
/// checks across the database, in the order of the book: those with both sides on the same account,
/// with a side under `under` (its code and sub-accounts) or with a kind given. The chart knows what
/// the kind must be (`accounting::analytics::entry`); the book only narrows the rows.
pub(crate) fn kind_candidates(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    under: &'static str,
) -> Result<Vec<StoredGlEntry>> {
    let sql = format!(
        "SELECT {cols} FROM led_core_gl_entries
          WHERE org_id = ?1 AND (?2 IS NULL OR date >= ?2) AND (?3 IS NULL OR date <= ?3)
            AND (dr_account = cr_account OR substr(dr_account, 1, length(?4)) = ?4
                 OR substr(cr_account, 1, length(?4)) = ?4 OR entry_kind IS NOT NULL)
          ORDER BY date, seq, recorder_id, source <> 'primary', source, line_no, id",
        cols = GlEntryRow::SELECT,
    );
    let mut stmt = ctx.conn().prepare_cached(&sql)?;
    let rows = stmt.query_map(rusqlite::params![org, from, to, under], stored_entry)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// A stored entry from a row read with the `SELECT` generated for [`GlEntryRow`] ([`at`]). The
/// account of a side that has none is `''`.
fn stored_entry(r: &rusqlite::Row<'_>) -> rusqlite::Result<StoredGlEntry> {
    let account = |i: usize| -> rusqlite::Result<String> {
        // saturate: a side without an account is stored as NULL and read as `''`, the account
        // of a `StoredGlEntry` a side does not have (the doc above)
        Ok(r.get::<_, Option<String>>(i)?.unwrap_or_default())
    };
    let sub = |i: [usize; 3]| -> rusqlite::Result<[Option<String>; 3]> {
        Ok([r.get(i[0])?, r.get(i[1])?, r.get(i[2])?])
    };
    Ok(StoredGlEntry {
        id: r.get(at::ID)?,
        recorder_id: r.get(at::RECORDER)?,
        org: r.get(at::ORG)?,
        line_no: r.get(at::LINE_NO)?,
        source: r.get(at::SOURCE)?,
        moment: Moment::new(r.get(at::DATE)?, r.get(at::SEQ)?),
        entry: GlEntry {
            dr: Account::stored(account(at::DR)?),
            cr: Account::stored(account(at::CR)?),
            amount: r.get(at::AMOUNT)?,
            dr_sub: sub(at::DR_SUB)?,
            cr_sub: sub(at::CR_SUB)?,
            dr_qty: r.get::<_, Option<i64>>(at::DR_QTY)?.map(Qty::from_scaled),
            cr_qty: r.get::<_, Option<i64>>(at::CR_QTY)?.map(Qty::from_scaled),
            dr_cur: stored_cur(r, at::DR_CUR, "дебеті")?,
            cr_cur: stored_cur(r, at::CR_CUR, "кредиті")?,
            invalid_currency: None,
            content: r.get(at::CONTENT)?,
            line_no: r.get(at::LINE_NO)?,
            moment: None,
            source: None,
            origin: {
                let sub = sub(at::ORIGIN_SUB)?;
                r.get::<_, Option<String>>(at::ORIGIN)?
                    .map(|account| -> rusqlite::Result<EntryOrigin> {
                        Ok(EntryOrigin {
                            account: Account::stored(account),
                            sub,
                            carrier: r.get(at::ORIGIN_CARRIER)?,
                            dims: r.get(at::ORIGIN_DIMS)?,
                        })
                    })
                    .transpose()?
            },
            explains: r.get(at::EXPLAINS)?,
            element_hint: None,
            dr_carrier: r.get(at::DR_CARRIER)?,
            cr_carrier: r.get(at::CR_CARRIER)?,
            kind: r.get(at::KIND)?,
            dr_dims: r.get(at::DR_DIMS)?,
            cr_dims: r.get(at::CR_DIMS)?,
            hints: SideHints::default(),
        },
    })
}

/// The amount in the currency of a side from the columns `{side}_currency` and
/// `{side}_cur_amount` (at `(currency, amount)`) of a stored entry ([`cur_of`]).
fn stored_cur(
    r: &rusqlite::Row<'_>,
    (currency_at, amount_at): (usize, usize),
    side: &str,
) -> rusqlite::Result<Option<CurAmount>> {
    let currency: Option<Currency> = r.get(currency_at)?;
    let amount = r.get::<_, Option<i64>>(amount_at)?.map(Amount::from_scaled);
    cur_of(side, currency, amount).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(
            amount_at,
            rusqlite::types::Type::Integer,
            e.into(),
        )
    })
}

/// Validates an entry against the chart. Returns user-facing messages.
pub(crate) fn check_entry(chart: &Chart, e: &GlEntry) -> std::result::Result<(), String> {
    let title = format!(
        "Проводка Дт {} Кт {}",
        if e.dr.is_empty() { "—" } else { &e.dr },
        if e.cr.is_empty() { "—" } else { &e.cr }
    );
    if e.dr.is_empty() && e.cr.is_empty() {
        return Err(format!("{title}: не вказано рахунків"));
    }
    if let Some(code) = &e.invalid_currency {
        return Err(format!(
            "{title}: код валюти «{code}» відсутній у переліку валют ISO 4217, наприклад USD"
        ));
    }
    let mut off = Vec::new();
    for (side, code, sub, qty, cur) in [
        ("Дт", &e.dr, &e.dr_sub, e.dr_qty, e.dr_cur),
        ("Кт", &e.cr, &e.cr_sub, e.cr_qty, e.cr_cur),
    ] {
        if code.is_empty() {
            continue;
        }
        let Some(acc) = chart.get(code) else {
            return Err(format!(
                "{title}: рахунок {code} відсутній у плані рахунків"
            ));
        };
        if !chart.is_leaf(code) {
            return Err(format!(
                "{title}: рахунок {code} має субрахунки, проводки можливі лише на субрахунок"
            ));
        }
        // The positions through the last one filled.
        let used = sub.len() - sub.iter().rev().take_while(|s| s.is_none()).count();
        if used > acc.subconto.len() {
            return Err(format!(
                "{title}: рахунок {side} {code} має {} вид(и) аналітики, передано {used}",
                acc.subconto.len()
            ));
        }
        if qty.is_some_and(|q| !q.is_zero()) && !acc.quantitative {
            return Err(format!("{title}: рахунок {code} не веде кількісний облік"));
        }
        if cur.is_some() && !acc.currency {
            return Err(format!("{title}: рахунок {code} не веде валютний облік"));
        }
        off.push(acc.off_balance);
    }
    // The closing reads the function account of an expense by element (class 8,
    // [`GlEntry::origin`]) to write off class 8 by the turnovers by origin, so it must be an
    // account of the chart (the database references it,
    // `led_core_gl_entries.origin_account REFERENCES pri_core_accounts`), a leaf with no more
    // analytics than it keeps, and on the balance sheet
    if let Some(o) = &e.origin {
        let code = o.account.as_str();
        let Some(acc) = chart.get(code) else {
            return Err(format!(
                "{title}: рахунок витрат {code} (рахунок-функція проводки) відсутній у плані рахунків"
            ));
        };
        if !chart.is_leaf(code) {
            return Err(format!(
                "{title}: рахунок витрат {code} має субрахунки, рахунком-функцією може бути лише субрахунок"
            ));
        }
        if acc.off_balance {
            return Err(format!(
                "{title}: позабалансовий рахунок {code} не може бути рахунком витрат проводки"
            ));
        }
        let used = o
            .sub
            .iter()
            .rposition(Option::is_some)
            .map(|i| i + 1)
            // saturate: an origin without subconto uses none of the analytics of its account
            .unwrap_or(0);
        if used > acc.subconto.len() {
            return Err(format!(
                "{title}: рахунок витрат {code} має {} вид(и) аналітики, передано {used}",
                acc.subconto.len()
            ));
        }
    }
    let single = e.dr.is_empty() || e.cr.is_empty();
    if single && !off.iter().all(|o| *o) {
        return Err(format!(
            "{title}: одностороння проводка можлива лише на позабалансовому рахунку"
        ));
    }
    if off.len() == 2 && off[0] != off[1] {
        return Err(format!(
            "{title}: позабалансовий рахунок не може кореспондувати з балансовим"
        ));
    }
    Ok(())
}

/// Scaled quantities and currency amounts of an entry, as stored.
#[derive(Debug)]
struct StorableValues {
    dr_qty: Option<i64>,
    cr_qty: Option<i64>,
    dr_cur_amount: Option<i64>,
    cr_cur_amount: Option<i64>,
}

/// The stored row of the entry `e` of `recorder` under `source` ([`GlEntryRow`]). Its values are
/// already checked against the limits of their types, so storage never saturates and account sums
/// stay far from the `i64` range.
fn gl_row<'a>(
    recorder: &Recorder,
    source: &'a MovementSource,
    e: &'a GlEntry,
    scaled: &StorableValues,
    moment: Moment,
    author: super::writer::Author,
) -> GlEntryRow<'a> {
    let opt = |s: &'a str| (!s.is_empty()).then_some(s);
    let origin = e.origin.as_ref();
    GlEntryRow {
        recorder_id: recorder.id,
        line_no: e.line_no,
        source,
        org_id: recorder.org,
        date: moment.date,
        seq: moment.seq,
        dr_account: opt(&e.dr),
        cr_account: opt(&e.cr),
        amount: e.amount.to_scaled(),
        dr_sub1: e.dr_sub[0].as_deref(),
        dr_sub2: e.dr_sub[1].as_deref(),
        dr_sub3: e.dr_sub[2].as_deref(),
        cr_sub1: e.cr_sub[0].as_deref(),
        cr_sub2: e.cr_sub[1].as_deref(),
        cr_sub3: e.cr_sub[2].as_deref(),
        dr_qty: scaled.dr_qty,
        cr_qty: scaled.cr_qty,
        dr_currency: e.dr_cur.map(CurAmount::currency),
        dr_cur_amount: scaled.dr_cur_amount,
        cr_currency: e.cr_cur.map(CurAmount::currency),
        cr_cur_amount: scaled.cr_cur_amount,
        content: &e.content,
        origin_account: origin.map(|o| o.account.as_str()),
        origin_sub1: origin.and_then(|o| o.sub[0].as_deref()),
        origin_sub2: origin.and_then(|o| o.sub[1].as_deref()),
        origin_sub3: origin.and_then(|o| o.sub[2].as_deref()),
        explain_subject: e.explains.as_deref(),
        dr_carrier: e.dr_carrier,
        cr_carrier: e.cr_carrier,
        origin_carrier: origin.and_then(|o| o.carrier),
        dr_dims: e.dr_dims,
        cr_dims: e.cr_dims,
        origin_dims: origin.and_then(|o| o.dims),
        entry_kind: e.kind,
        author,
    }
}

fn storable_values(e: &GlEntry) -> Result<StorableValues> {
    let too_large = |what: &str, value: String| {
        Error::validation(format!(
            "Проводка Дт {} Кт {}: {what} {value} перевищує допустиму межу",
            e.dr, e.cr
        ))
    };
    let amount = |what: &str, a: Option<Amount>| -> Result<Option<i64>> {
        match a {
            None => Ok(None),
            Some(a) if a.in_range() => Ok(Some(a.try_to_scaled()?)),
            Some(a) => Err(too_large(what, a.to_string())),
        }
    };
    let qty = |q: Option<Qty>| -> Result<Option<i64>> {
        match q {
            None => Ok(None),
            Some(q) if q.in_range() => Ok(Some(q.try_to_scaled()?)),
            Some(q) => Err(too_large("кількість", q.to_string())),
        }
    };
    amount("сума", Some(e.amount))?;
    Ok(StorableValues {
        dr_qty: qty(e.dr_qty)?,
        cr_qty: qty(e.cr_qty)?,
        dr_cur_amount: amount("валютна сума", e.dr_cur_amount())?,
        cr_cur_amount: amount("валютна сума", e.cr_cur_amount())?,
    })
}

impl ReadCtx<'_> {
    /// Whether `recorder` already holds exactly the row `e` (numbered: `e.line_no` > 0) under
    /// `source` at line `e.line_no`: the columns [`WriteCtx::insert_gl_entry`] would write are
    /// compared with the stored ones (`WriteCtx::replace_changed`). An empty entry counts as
    /// unchanged when the line has no row.
    pub(crate) fn gl_line_unchanged(
        &self,
        recorder: &Recorder,
        source: &MovementSource,
        e: &GlEntry,
    ) -> Result<bool> {
        // The stored rows of this line number as canonical lines (compared as bytes in Rust; SQL
        // builds no canonical line).
        let stored = stored_lines_of_line(self.conn(), &recorder.id, source, e.line_no)?;
        if e.is_empty() {
            return Ok(stored.is_empty());
        }
        let [stored] = stored.as_slice() else {
            return Ok(false);
        };
        // The row as the write would store it: its sides resolved.
        let chart = self.chart()?;
        let Some(resolved) = self.resolved_entry(recorder, e, &chart)? else {
            return Ok(false);
        };
        let e = resolved.as_ref();
        let scaled = storable_values(e)?;
        let moment = recorder.moment_of(e.moment);
        // The declaration's canonical line covers every guarded column, including the class 8
        // function account, the cost objects, the sets and the text. The author is not part of the
        // line: this row is only compared.
        let row = gl_row(
            recorder,
            source,
            e,
            &scaled,
            moment,
            super::writer::Author::COMPARED_ONLY,
        );
        Ok(*stored == row.canonical_line()?)
    }
}

/// The canonical lines of the stored rows of `recorder` under `source` at the line `line_no`.
fn stored_lines_of_line(
    conn: &rusqlite::Connection,
    recorder: &Id,
    source: &str,
    line_no: i64,
) -> Result<Vec<Vec<u8>>> {
    type G = GlEntryRow<'static>;
    static SQL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let sql = SQL.get_or_init(|| {
        format!(
            "SELECT {} FROM {} WHERE recorder_id = ?1 AND source = ?2 AND line_no = ?3",
            G::GUARDED_COLUMNS,
            G::TABLE
        )
    });
    let mut stmt = conn.prepare_cached(sql)?;
    let mut rows = stmt.query(rusqlite::params![recorder, source, line_no])?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        out.push(super::canonical::stored_line::<G>(r, 0)?);
    }
    Ok(out)
}

impl WriteCtx<'_> {
    /// Validates an entry against the chart and inserts it. Empty entries (all amounts zero) are
    /// skipped and `None` is returned. `author` is the version of the module that writes it
    /// ([`super::writer::author`]), resolved by the platform's writer.
    pub(in crate::platform::ledger) fn insert_gl_entry(
        &mut self,
        recorder: &Recorder,
        source: &MovementSource,
        e: &GlEntry,
        chart: &Chart,
        author: super::writer::Author,
    ) -> Result<Option<i64>> {
        if e.is_empty() {
            return Ok(None);
        }
        // Decompose the sides into the slots, the cost object and the set before the chart checks
        // (a slot filled here may be required) and before the class 8 transformation (which carries
        // them into `origin_*`).
        let resolved = self.resolve_entry(recorder, source, e, chart)?;
        let e = resolved.as_ref();
        check_entry(chart, e).map_err(Error::validation)?;
        self.check_analytics(recorder, source, e, chart)?;
        storable_values(e)?;
        // Checks the limits of the calculator or closing step that is writing now on the entry as
        // the writer built it (the transformation below is the core's, not the writer's).
        self.derived_entry_check(&recorder.id, source, e)?;
        // Only a type that writes records may have the document's own entry.
        if source.is_primary() {
            self.judge_entry_grant(recorder, recorder.moment_of(e.moment).date)?;
        }
        self.integrity_before_write(&recorder.id)?;
        // The transformation of the write path by the accounting policy (class 8,
        // `super::transform`): the rows the entry is written as.
        let rows = super::transform::transform_entry(self, recorder, source, e, chart)?;
        let mut first = None;
        let written = match &rows {
            Some(rows) => rows.as_slice(),
            None => std::slice::from_ref(e),
        };
        for row in written {
            if rows.is_some() {
                check_entry(chart, row).map_err(Error::validation)?;
            }
            // The rows the core writes instead of the entry keep the subject that explains it.
            let explained;
            let row = match (&row.explains, &e.explains) {
                (None, Some(subject)) => {
                    explained = row.clone().explains(subject.clone());
                    &explained
                }
                _ => row,
            };
            let id = self.insert_entry_row(recorder, source, row, author)?;
            first = first.or(Some(id));
        }
        self.integrity_after_write(&recorder.id, Some(source.as_str()));
        Ok(first)
    }

    /// Applies the entry rules that the accounting core registered ([`super::entry_rules`]: the
    /// ceiling of the cost object and of the sets of dimensions, the kinds of an entry) to the
    /// entry as its writer built it. Each problem is reported under its rule: 1001 for a document,
    /// an internal error for a derived writer and for a defect in the core.
    fn check_analytics(
        &mut self,
        recorder: &Recorder,
        source: &MovementSource,
        e: &GlEntry,
        chart: &Chart,
    ) -> Result<()> {
        use super::entry_rules::{Blame, EntryCheck, EntryRules};
        let app = self.app();
        let Some(rules) = app.slot::<EntryRules>() else {
            return Ok(());
        };
        let mut problems = Vec::new();
        {
            let read = self.read();
            let check = EntryCheck { recorder, chart };
            for rule in &rules.0 {
                problems.extend(rule(&read, &check, e)?);
            }
        }
        if problems.is_empty() {
            return Ok(());
        }
        let closing_step = app
            .closing_steps()
            .iter()
            .any(|s| s.code() == source.as_str());
        let derived = closing_step || !self.integrity_state().ledger.scopes.is_empty();
        // An entry without its own moment takes the recorder's moment.
        let date = match e.moment {
            Some(m) => m.date,
            None => recorder.moment.date,
        };
        let title = format!(
            "Проводка Дт {} Кт {}",
            if e.dr.is_empty() { "—" } else { e.dr.code() },
            if e.cr.is_empty() { "—" } else { e.cr.code() }
        );
        for p in problems {
            let text = format!("{title}: {}", p.text);
            let details = serde_json::to_value(EntryProblemDetails {
                line: e.line_no,
                source,
                sides: &p.sides,
            })?;
            let finding = crate::platform::integrity::Finding::new(text.clone())
                .org(recorder.org)
                .document(recorder.id)
                .at(date)
                .key(details.clone())
                .details(details);
            let error = if derived || p.blame == Blame::Core {
                Error::internal(text)
            } else {
                Error::validation(text)
            };
            self.write_rule_violation(p.rule, finding, error)?;
        }
        Ok(())
    }

    /// One row of [`WriteCtx::insert_gl_entry`] (checked): the insert, the lock of the period,
    /// the monthly totals and the watchers of entries.
    fn insert_entry_row(
        &mut self,
        recorder: &Recorder,
        source: &MovementSource,
        e: &GlEntry,
        author: super::writer::Author,
    ) -> Result<i64> {
        let scaled = storable_values(e)?;
        let moment = recorder.moment_of(e.moment);
        // The row of the books' column declaration: `INSERT` and the order of its values are
        // generated from it.
        let row = gl_row(recorder, source, e, &scaled, moment, author);
        super::columns::insert_row::<GlEntryRow<'_>>(self.conn(), &row.insert_params())?;
        let rowid = store::last_insert_id(self.conn());
        // `engine.period_lock_movements` (Закон № 996-XIV ст. 9 ч. 5, 7)
        self.guard_locked_insert(
            LockedRow::Entry,
            AnyDocRef(recorder.id),
            &recorder.org,
            moment.date,
            rowid,
        )?;
        self.touch(&recorder.id);
        // Note that the organization's entries changed from the row's date.
        self.note_books(
            &recorder.org,
            super::writer::InputClass::Entries,
            moment.date.into(),
        )?;
        // The monthly totals (the folds of the derived data, `totals.rs`): the sides of the row as
        // stored.
        for side in super::totals::gl_sides(&row, 1) {
            self.note_item_touch(&side, moment);
            self.note_total(super::totals::TotalDelta::Gl(side));
        }
        self.note_entry_touch(&recorder.id, || {
            Ok(vec![e.dr.to_string(), e.cr.to_string()])
        })?;
        Ok(rowid)
    }

    /// Remembers the item in a foreign currency that a document or a closing step moved, when a
    /// calculator watches its account (`Calculator::watches_items`).
    fn note_item_touch(&mut self, side: &super::totals::GlSide, moment: Moment) {
        use super::totals::KeyPart;
        if self.entry_writer.is_some() {
            return;
        }
        let part = |p: KeyPart| {
            KeyPart::ALL
                .iter()
                .position(|k| *k == p)
                .map(|i| side.parts[i].clone())
                .filter(|v| !v.is_empty())
        };
        let Some(currency) = part(KeyPart::Currency).filter(|c| c != "UAH") else {
            return;
        };
        let watched = self.app().calculators().iter().any(|c| {
            c.watches_items()
                .iter()
                .any(|p| side.account.starts_with(p))
        });
        if watched {
            let subs = [KeyPart::Sub1, KeyPart::Sub2, KeyPart::Sub3].map(part);
            self.item_touches.insert(crate::ctx::ItemTouch {
                org: side.org,
                account: side.account.clone(),
                subs,
                currency,
                moment,
            });
        }
    }

    /// Remembers that the running calculator touched entries of `recorder` on `accounts`, when
    /// another calculator watches entries (`Calculator::watches_entries`).
    fn note_entry_touch(
        &mut self,
        recorder: &Id,
        accounts: impl FnOnce() -> Result<Vec<String>>,
    ) -> Result<()> {
        let Some(writer) = self.entry_writer.clone() else {
            return Ok(());
        };
        if !self
            .app()
            .calculators()
            .iter()
            .any(|c| c.code() != writer && !c.watches_entries().is_empty())
        {
            return Ok(());
        }
        let accounts = accounts()?;
        if accounts.is_empty() {
            return Ok(());
        }
        self.entry_touches.push(crate::ctx::EntryTouch {
            recorder: *recorder,
            writer,
            accounts,
        });
        Ok(())
    }

    /// Deletes entries of a recorder (optionally of one source and/or line).
    pub(in crate::platform::ledger) fn delete_gl_entries(
        &mut self,
        recorder_id: &Id,
        source: Option<&str>,
        line_no: Option<i64>,
    ) -> Result<usize> {
        // What a calculator or a closing step may delete.
        self.derived_delete_check(recorder_id, source, LockedRow::Entry)?;
        // `engine.period_lock_movements`: entries of the closed period about to go
        self.guard_locked_delete(LockedRow::Entry, recorder_id, source, line_no)?;
        // Entries of a module that the build lacks are kept (the «модуль відсутній» mode).
        self.guard_absent_authors(
            super::writer::author::AuthoredTable::Entries,
            recorder_id,
            source,
            line_no,
            None,
        )?;
        self.integrity_before_write(recorder_id)?;
        // The DELETE returns what the totals and the entry watchers need (RETURNING: one statement,
        // prepared and run inside the write API flag). The SQL text is built once per process, so
        // the statement is cached: a replay of a key deletes the corrections of every step.
        static SQL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let sql = SQL.get_or_init(|| {
            format!(
                "DELETE FROM led_core_gl_entries WHERE recorder_id = ?1 AND (?2 IS NULL OR source = ?2)
                 AND (?3 IS NULL OR line_no = ?3)
                 RETURNING {returning}",
                returning = super::totals::gl_returning().sql_text()
            )
        });
        let conn = self.conn();
        type Gone = (Id, chrono::NaiveDate, Vec<super::totals::GlSide>);
        let gone: Vec<Gone> = crate::platform::write_guard::platform_write(|| {
            let mut stmt = conn.prepare_cached(sql)?;
            let rows = stmt.query_map(rusqlite::params![recorder_id, source, line_no], |r| {
                Ok((r.get(0)?, r.get(1)?, super::totals::gl_sides_deleted(r)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })?;
        let n = gone.len();
        // The accounts of the entries a calculator deletes, for the watchers of entries.
        self.note_entry_touch(recorder_id, || {
            Ok(gone
                .iter()
                .flat_map(|g| &g.2)
                .map(|s| s.account.clone())
                .collect())
        })?;
        // Note that the organization's entries changed from the date of every deleted row.
        for (org, date, _) in &gone {
            self.note_books(org, super::writer::InputClass::Entries, (*date).into())?;
        }
        // The monthly totals lose the deleted entries.
        for (_, date, sides) in gone {
            for side in sides {
                // The start of the day: a later document of the same day is replayed too.
                self.note_item_touch(&side, Moment::start_of(date));
                self.note_total(super::totals::TotalDelta::Gl(side));
            }
        }
        if n > 0 {
            self.touch(recorder_id);
            self.integrity_after_write(recorder_id, source);
        }
        Ok(n)
    }
}

/// Rewrites the debit side of `recorder`'s entries, bypassing the writer of the books: a fixture
/// for tests of old databases (`engine::testing::TestApp::legacy_entry`). It exists only in test
/// builds and lives next to the writer of the books, so that no other module writes their rows (the
/// checks `ledger-writes`, `writer-sql`).
#[cfg(any(test, feature = "test-stubs"))]
pub(crate) fn rewrite_debit_for_tests(
    conn: &rusqlite::Connection,
    recorder: &str,
    dr: &str,
    subs: [Option<String>; 3],
) -> rusqlite::Result<usize> {
    let [s1, s2, s3] = subs;
    crate::platform::write_guard::platform_write(|| {
        conn.execute(
            "UPDATE led_core_gl_entries SET dr_account = ?1, dr_sub1 = ?2, dr_sub2 = ?3, dr_sub3 = ?4
             WHERE recorder_id = ?5",
            rusqlite::params![dr, s1, s2, s3, recorder],
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounting::chart::chart_291;

    fn chart() -> Chart {
        Chart::from_accounts(chart_291())
    }

    #[test]
    fn entry_checks() {
        let c = chart();
        let a = Amount::from_int(10);
        assert!(check_entry(&c, &GlEntry::new("361", "702", a)).is_ok());
        assert!(
            check_entry(&c, &GlEntry::new("36", "702", a))
                .unwrap_err()
                .contains("має субрахунки")
        );
        assert!(
            check_entry(&c, &GlEntry::new("999", "702", a))
                .unwrap_err()
                .contains("відсутній")
        );
        assert!(
            check_entry(&c, &GlEntry::new("361", "702", a).dr_subs(["a", "b", "c"]))
                .unwrap_err()
                .contains("аналітики")
        );
        assert!(
            check_entry(&c, &GlEntry::new("361", "702", a).dr_qty(Qty::from_int(1)))
                .unwrap_err()
                .contains("кількісний")
        );
        assert!(check_entry(&c, &GlEntry::new("281", "631", a).dr_qty(Qty::from_int(1))).is_ok());
        assert!(
            check_entry(
                &c,
                &GlEntry::new("311", "702", a).dr_cur(CurAmount::new(a, Currency::USD))
            )
            .unwrap_err()
            .contains("валютний")
        );
        assert!(
            check_entry(
                &c,
                &GlEntry::new("312", "702", a).dr_cur(CurAmount::new(a, Currency::USD))
            )
            .is_ok()
        );
        assert!(check_entry(&c, &GlEntry::debit_only("01", a)).is_ok());
        assert!(
            check_entry(&c, &GlEntry::debit_only("281", a))
                .unwrap_err()
                .contains("одностороння")
        );
        assert!(
            check_entry(&c, &GlEntry::new("01", "281", a))
                .unwrap_err()
                .contains("забалансовий")
        );
        assert!(check_entry(&c, &GlEntry::new("", "", a)).is_err());
    }

    /// An amount over the limit of the storage is refused by name, never cut.
    #[test]
    fn an_amount_over_the_limit_is_refused() {
        let huge = Amount::from_int(i64::MAX);
        let refused = |e: GlEntry| storable_values(&e).unwrap_err().to_string();

        assert!(refused(GlEntry::new("361", "702", huge)).contains("сума"));
        let in_currency = GlEntry::new("312", "702", Amount::from_int(1))
            .dr_cur(CurAmount::new(huge, Currency::USD));
        assert!(refused(in_currency).contains("валютна сума"));
        let of_quantity =
            GlEntry::new("281", "631", Amount::from_int(1)).dr_qty(Qty::from_int(i64::MAX));
        assert!(refused(of_quantity).contains("кількість"));
    }

    #[test]
    fn empty_entries() {
        assert!(GlEntry::new("361", "702", Amount::ZERO).is_empty());
        assert!(
            !GlEntry::new("281", "281", Amount::ZERO)
                .dr_qty(Qty::from_int(1))
                .is_empty()
        );
        assert!(!GlEntry::new("361", "702", Amount::from_scaled(1)).is_empty());
        // An exchange difference in a currency: hryvnias, no currency amount.
        assert!(
            GlEntry::new("312", "714", Amount::ZERO)
                .dr_cur(CurAmount::zero(Currency::USD))
                .is_empty()
        );
        assert!(
            !GlEntry::new("312", "714", Amount::ZERO)
                .dr_cur(CurAmount::new(Amount::from_int(1), Currency::USD))
                .is_empty()
        );
    }

    #[test]
    fn a_currency_read_from_a_code_is_the_typed_one() {
        let a = Amount::from_int(100);
        let usd = CurAmount::new(a, Currency::USD);
        let old = GlEntry::new("312", "702", a)
            .dr_cur_read(Currency::parse("USD"), a)
            .cr_cur_read(Currency::parse("usd"), a);
        let new = GlEntry::new("312", "702", a).dr_cur(usd).cr_cur(usd);
        assert_eq!(old, new);
        assert_eq!(old.dr_currency_code().as_deref(), Some("USD"));
        assert_eq!(old.cr_cur_amount(), Some(a));
        assert_eq!(GlEntry::new("312", "702", a).dr_currency_code(), None);
    }

    #[test]
    fn a_currency_that_is_not_iso_4217_rejects_the_entry() {
        let a = Amount::from_int(100);
        let e = GlEntry::new("312", "702", a).dr_cur_read(Currency::parse("ДОЛ"), a);
        assert_eq!(e.dr_cur, None);
        assert_eq!(
            check_entry(&chart(), &e).unwrap_err(),
            "Проводка Дт 312 Кт 702: код валюти «ДОЛ» відсутній у переліку валют ISO 4217, \
             наприклад USD"
        );
        // Three Latin letters that are no code of the list too.
        let e = GlEntry::new("312", "702", a).dr_cur_read(Currency::parse("XYZ"), a);
        assert_eq!(
            check_entry(&chart(), &e).unwrap_err(),
            "Проводка Дт 312 Кт 702: код валюти «XYZ» відсутній у переліку валют ISO 4217, \
             наприклад USD"
        );
        // Not «empty» even with nothing else in it, so it is not skipped silently.
        assert!(
            !GlEntry::new("312", "702", Amount::ZERO)
                .dr_cur_read(Currency::parse(""), Amount::ZERO)
                .is_empty()
        );
    }

    #[test]
    fn the_json_of_an_entry_keeps_the_keys_of_the_currency() {
        let a = Amount::from_int(100);
        let e = GlEntry::new("312", "714", a)
            .dr_cur(CurAmount::zero(Currency::USD))
            .content("Курсова різниця");
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["drCurrency"], serde_json::json!("USD"));
        assert_eq!(v["drCurAmount"], serde_json::json!(Amount::ZERO));
        assert_eq!(v["crCurrency"], serde_json::Value::Null);
        assert_eq!(v["crCurAmount"], serde_json::Value::Null);
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "dr",
                "cr",
                "amount",
                "drSub",
                "crSub",
                "drQty",
                "crQty",
                "drCurrency",
                "drCurAmount",
                "crCurrency",
                "crCurAmount",
                "content",
                "lineNo",
                "moment"
            ]
        );
        let back: GlEntry = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(back, e);
        // An amount in a currency without the currency is not read as one.
        let mut bad = v;
        bad["drCurrency"] = serde_json::Value::Null;
        let err = serde_json::from_value::<GlEntry>(bad)
            .unwrap_err()
            .to_string();
        assert!(err.contains("без коду валюти"), "{err}");
    }
}

#[cfg(test)]
mod same_line_tests {
    use super::*;
    use crate::testing::TestApp;

    /// A rewrite compares the canonical line of the stored row with that of the row about to be
    /// written, as bytes in Rust (no SQL text of a line). The same entry gives the same line; a
    /// different text, cost object or kind does not.
    #[test]
    fn same_line_is_compared_in_rust() {
        let mut t = TestApp::new();
        let org = t.org("ТОВ «Рядок»");
        let doc = t.manual(org, "2026-01-15", &[("23", "631", "100")]);
        let stored = t.read(|ctx| ctx.recorder_entries(&doc));
        let [stored] = stored.as_slice() else {
            panic!("one entry: {stored:?}");
        };
        let recorder = crate::testing::recorder(crate::typed::AnyDocRef(doc), org, stored.moment);
        let same = |e: &GlEntry| t.read(|ctx| ctx.gl_line_unchanged(&recorder, &stored.source, e));
        let e = stored.entry.clone().line(stored.line_no);
        assert!(same(&e));
        assert!(!same(&e.clone().content("Інший зміст")));
        let mut with_carrier = e.clone();
        with_carrier.dr_carrier = Some(org);
        assert!(!same(&with_carrier));
        let mut with_kind = e.clone();
        with_kind.kind = Some(EntryKind::Allocation);
        assert!(!same(&with_kind));
    }
}
