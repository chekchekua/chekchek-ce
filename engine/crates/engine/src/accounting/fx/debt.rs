//! The exchange difference of a settled currency debt: the calculator [`DebtDifference`] (source
//! [`CODE`] `fx_settlement`, «Курсова різниця») is the only writer of the difference that a
//! payment, a refund or a return books on the date of the operation for the part of a currency
//! monetary item that it settles.
//!
//! Law: НП(С)БО 21 «Вплив змін валютних курсів» (наказ Мінфіну № 193, ред. від 05.11.2024,
//! https://zakon.rada.gov.ua/laws/show/z0515-00), п. 4: receivables and payables to be settled in a
//! fixed amount of a currency are monetary items; п. 8: «Визначення курсових різниць за монетарними
//! статтями в іноземній валюті проводиться на дату балансу, а також на дату здійснення
//! господарської операції в її межах»; абз. 2–3: 714 / 945 for operating activity, 744 / 974 for
//! investing and financing (one rule of the core, [`super::difference_targets`]); п. 6: an advance
//! is a non-monetary item kept at the rate of the day it was paid or received.
//!
//! **Why a calculator, not the posting**: the settled part leaves the item at its book value, the
//! proportional share of the item's hryvnias just before the document (the average valuation; an
//! advance leaves at its historical value), and that value depends on every earlier document of the
//! item. A document entered or changed back-dated changes the book value before the later
//! settlements, so their differences follow the final chronology (the scenario
//! `cash/fx-backdated-payment-recalculates-later-settlement`). The rule
//! `fx_settlement.incremental_equals_full`, which the engine derives for every calculator, checks
//! it. A document declares only **what** it settles at the rate of its date (the attribute
//! [`FX_DEBT`] of its movement) and never writes the difference: [`book_difference`] is private to
//! the core (`engine-seal`, `debt_difference_outside_calculator`), and the rule
//! `engine.fx_difference_by_calculator` rolls back a posting that books one itself.
//!
//! Two kinds of keys:
//!
//! * **a contract**: a key of the register `settlements` (counterparty, contract, side) of a
//!   contract in a foreign currency. Its movements are replayed in moment order from the change,
//!   the balance of the register carried on in memory; a movement marked [`FX_DEBT`] is one of:
//!   - a payment (the document's entries money ↔ the debt account, Дт 31 Кт 362 / Дт 632 Кт 31):
//!     the settled part against the share of the debt account just before it
//!     ([`settlements::fx::settled_difference`]);
//!   - a refund of an advance (money ↔ the advance account, Дт 681 Кт 31 / Дт 31 Кт 371): the
//!     refunded advance at its historical value ([`settlements::fx::advance_refund_difference`]);
//!   - a payment taken wholly into an advance beside a debt that it does not settle (Дт 31 Кт 681
//!     / Дт 371 Кт 31): no difference, since the advance is a non-monetary item (п. 6);
//!   - a return or a price decrease (no money): the part of the debt it settles is taken against
//!     its book value, and the part above the debt is an advance at the rate of the document, with
//!     no difference ([`settlements::fx::return_difference`]).
//!
//!   The calculator writes the entry Дт 362 Кт 714 / Дт 945 Кт 362 (632, 681, 371) and the
//!   hryvnia-only movement of `settlements` (`engine.settlements_match_ledger`). The split of the
//!   money into the debt and the advance is the job of the calculator `settlement_split`: this one
//!   runs after it in every round ([`Calculator::after`]) and reads the split it left.
//! * **a money holder**: a key of the register `cash` in a foreign currency, for the money
//!   documents that settle a currency item outside the settlements of a contract (the attribute
//!   [`FX_DEBT`] of their `cash` movement): «Інша операція» on a currency account (685, 377, 372
//!   …), the refund of an overpayment that the buyer demanded back on 685, and payments under a
//!   financial contract (a loan, a deposit, interest, an operating lease). Every entry of the
//!   document between the money and a currency item settles the item: its hryvnias against the
//!   share of the item's ledger balance (the account with its subconto, in the currency) just
//!   before the document, plus what the document itself added to it first (the interest a repayment
//!   accrues up to its date). The later settlements of the same item from another holder are
//!   computed again too ([`DebtDifference`] reads them by item), as are the refunds of a contract's
//!   685 after a change of the demand that moved the overpayment there (its `settlements` movement
//!   carries [`DebtValue::Book`]).
//!
//!   The reads do not grow with the documents that settle an item ([`ItemLedgers`]): the entries of
//!   the item from the first moment the run needs it are read once (the documents that settle it
//!   from a holder are found among them), and its balance just before that moment once, when a
//!   document needs it. The balance just before every later document is carried on in memory with
//!   the entries of every source, the differences just booked in place of the stored ones (as
//!   `fx_money` carries the balance of a holder).
//!
//! Advances (371, 681) are non-monetary items (п. 6): they are never revalued, and a refund takes
//! them out at the historical value. Only the documents of modules declare a settlement: documents
//! taken as entered («Введення залишків», «Ручна операція»; Закон № 996-XIV ст. 9) and
//! «Взаємозалік» declare none and get no difference; the month-end revaluation brings the item to
//! the rate.

use std::collections::{BTreeMap, BTreeSet};

use kernel::{Amount, CurAmount, Currency, Id, Moment, MomentBound, Valued};
use serde::{Deserialize, Serialize};

use crate::MovementSource;
use crate::accounting::cash::{CashRecord, HolderKind, REGISTER as CASH_REGISTER};
use crate::accounting::fx::revaluation::ADVANCE_BESIDE_DEBT;
use crate::accounting::rule_start::acts_on;
use crate::accounting::settlements::{
    self, Balance, LedgerParts, Position, SettlementKey, SettlementRecord, Side,
    accounts::SideAccounts,
};
use crate::document::MovementSet;
use crate::error::{Error, Result};
use crate::gl::{AccBalanceRow, AccountQuery, EntryQuery, GlEntry, StoredGlEntry};
use crate::kinds::Contract;
use crate::platform::ledger::calc::{Calculator, DimKey, Span, Writes};
use crate::platform::ledger::derived::DerivedTx;
use crate::posting::PostingReads;
use crate::registers::{DimFilter, MovementQuery, Recorder, RegMovement, StoredMovement};
use crate::typed::Kind;

/// The code of the calculator [`DebtDifference`]: the source of the exchange differences of the
/// settled currency items.
pub const CODE: &str = "fx_settlement";

/// The attribute of a movement by which a document declares that it settles currency items at the
/// rate of its date ([`DebtValue`]): on its `settlements` movement, the debt (or the advance) of
/// its contract; on its `cash` movement, the items its money is posted against.
pub const FX_DEBT: &str = "fxDebt";

/// What the document left in the registers of the items it settles ([`FX_DEBT`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DebtValue {
    /// The items moved at the rate of the date, as the ledger: the difference moves the register
    /// of the item too (`settlements`, `accountable`).
    Rate,
    /// The register of the item took its book value already (the debt of a financial contract,
    /// `finance_debt`): the difference is an entry only.
    Book,
}

impl DebtValue {
    /// The declaration of a stored movement (`None` if there is none); a value that is not a
    /// [`DebtValue`] is a data error.
    pub fn of(m: &StoredMovement) -> Result<Option<DebtValue>> {
        let Some(v) = m.attrs.as_ref().and_then(|a| a.get(FX_DEBT)) else {
            return Ok(None);
        };
        serde_json::from_value(v.clone())
            .map(Some)
            .map_err(|e| crate::error::Error::internal(format!("«{FX_DEBT}» руху {}: {e}", m.id)))
    }

    /// `m` with the declaration (other attributes kept).
    pub fn stamp(self, mut m: RegMovement) -> RegMovement {
        let mut attrs = match m.attrs.take() {
            Some(serde_json::Value::Object(o)) => o,
            _ => serde_json::Map::new(),
        };
        attrs.insert(FX_DEBT.into(), serde_json::json!(self));
        m.attrs = Some(serde_json::Value::Object(attrs));
        m
    }
}

/// The accounts of the calculator's entries: currency items (34 investments, 36 / 37 receivables
/// and advances, 50 – 53, 60 – 63 liabilities, 68 other liabilities and advances received) and the
/// exchange differences of operating and non-operating activity.
const ACCOUNTS: &[&str] = &[
    crate::acc::SHORT_TERM_BILLS_RECEIVED.code(),
    crate::acc::CUSTOMERS.code(),
    crate::acc::OTHER_DEBTORS_GROUP.code(),
    crate::acc::LONG_TERM_LOANS.code(),
    crate::acc::LONG_TERM_BILLS_ISSUED.code(),
    crate::acc::BONDS.code(),
    crate::acc::LONG_TERM_LEASE_LIABILITIES.code(),
    crate::acc::OTHER_LONG_TERM_LIABILITIES.code(),
    crate::acc::SHORT_TERM_LOANS.code(),
    crate::acc::CURRENT_PORTION_OF_LONG_TERM_DEBT.code(),
    crate::acc::SHORT_TERM_BILLS_ISSUED.code(),
    crate::acc::SUPPLIERS_GROUP.code(),
    crate::acc::OTHER_SETTLEMENTS.code(),
    crate::acc::OPERATING_EXCHANGE_GAINS.code(),
    crate::acc::OPERATING_EXCHANGE_LOSSES.code(),
    crate::acc::NON_OPERATING_EXCHANGE_GAINS.code(),
    crate::acc::NON_OPERATING_EXCHANGE_LOSSES.code(),
];

/// The accounts of the items outside the settlements of a contract.
const ITEMS: &[&str] = &[
    crate::acc::OTHER_DEBTORS_GROUP.code(),
    crate::acc::LONG_TERM_LOANS.code(),
    crate::acc::LONG_TERM_LEASE_LIABILITIES.code(),
    crate::acc::OTHER_LONG_TERM_LIABILITIES.code(),
    crate::acc::SHORT_TERM_LOANS.code(),
    crate::acc::CURRENT_PORTION_OF_LONG_TERM_DEBT.code(),
    crate::acc::OTHER_SETTLEMENTS.code(),
];

/// The registers of the items that the difference moves with the entry ([`DebtValue::Rate`]).
const REGISTERS: &[&str] = &[
    SettlementRecord::CODE,
    crate::accounting::accountable::REGISTER,
];

/// The account and the contract of an item, and the month: the accounting policy is dated, and one
/// run goes over many months.
type TargetsKey = (
    String,
    Option<crate::typed::Ref<crate::kinds::Contract>>,
    kernel::Period,
);

/// What the entries read once per run of the calculator: the chart, the accounts and the items
/// of a gain and a loss, by [`TargetsKey`].
#[derive(Default)]
pub(crate) struct Refs {
    chart: Option<crate::Chart>,
    targets: BTreeMap<TargetsKey, super::FxTargets>,
    items: BTreeMap<(&'static str, &'static str), Option<Id>>,
    registers: Option<crate::register_side::RegisterAccounts>,
}

impl Refs {
    /// The chart of accounts (an `Arc` inside: a clone is cheap).
    fn chart(&mut self, ctx: &dyn PostingReads) -> Result<crate::Chart> {
        if let Some(c) = &self.chart {
            return Ok(c.clone());
        }
        let c = ctx.chart()?;
        self.chart = Some(c.clone());
        Ok(c)
    }

    fn targets(
        &mut self,
        ctx: &dyn PostingReads,
        org: &Id,
        date: kernel::Date,
        account: &str,
        contract: Option<crate::typed::Ref<crate::kinds::Contract>>,
    ) -> Result<super::FxTargets> {
        let key = (account.to_string(), contract, kernel::Period::of(date));
        if let Some(t) = self.targets.get(&key) {
            return Ok(*t);
        }
        let t = super::difference_targets(ctx, org, date, account, contract)?;
        self.targets.insert(key, t);
        Ok(t)
    }

    fn item(
        &mut self,
        ctx: &dyn PostingReads,
        catalog: &'static str,
        code: &'static str,
    ) -> Result<Option<Id>> {
        if let Some(id) = self.items.get(&(catalog, code)) {
            return Ok(*id);
        }
        let id = ctx.catalog_by_code(catalog, code)?.map(|i| i.id);
        self.items.insert((catalog, code), id);
        Ok(id)
    }
}

/// One difference to book on a currency item ([`book_difference`]).
#[derive(Debug, Clone)]
pub(crate) struct Difference {
    /// The account of the item and its subconto.
    pub account: String,
    pub subs: [Option<String>; 3],
    /// The contract of the item (it names the activity of the difference).
    pub contract: Option<Id>,
    pub currency: Currency,
    /// The change of the item's hryvnias on its debit: positive is a gain Дт item Кт 714 (744),
    /// more receivable or less payable; negative is a loss Дт 945 (974) Кт item.
    pub debit: Amount,
    pub content: String,
}

/// A difference entry added to `set` on `line`: Дт item Кт 714 (744) or Дт 945 (974) Кт item, with
/// the side of the item named in its currency with no amount in it (НП(С)БО 21 п. 8). Private to
/// the core: the calculator [`DebtDifference`] is the only writer (a module that books it in a
/// posting does not compile: `engine-seal`, `debt_difference_outside_calculator`).
pub(crate) fn book_difference(
    ctx: &dyn PostingReads,
    set: &mut MovementSet,
    org: &Id,
    date: kernel::Date,
    refs: &mut Refs,
    d: &Difference,
    line: i64,
) -> Result<()> {
    if d.debit.is_zero() {
        return Ok(());
    }
    let t = refs.targets(
        ctx,
        org,
        date,
        &d.account,
        d.contract.map(crate::typed::Ref::new),
    )?;
    let gain = d.debit.is_positive();
    let (other, kind, item) = if gain {
        (
            t.gain,
            "income_item",
            refs.item(ctx, "income_item", t.gain_item)?,
        )
    } else {
        (
            t.loss,
            "expense_item",
            refs.item(ctx, "expense_item", t.loss_item)?,
        )
    };
    let chart = refs.chart(ctx)?;
    let currency_account = chart.get(&d.account).is_some_and(|a| a.currency);
    let none = CurAmount::zero(d.currency);
    let subs = d.subs.clone().map(|s| s.filter(|v| !v.is_empty()));
    let mut e = if d.debit.is_positive() {
        let mut e = GlEntry::between(
            crate::typed::Account::stored(&d.account),
            crate::typed::Account::stored(other),
            d.debit,
        );
        e.dr_sub = subs;
        if currency_account {
            e = e.dr_cur(none);
        }
        if let Some(id) = item {
            e = e.cr_by_kind(&chart, [(kind, id)]);
        }
        e
    } else {
        let mut e = GlEntry::between(
            crate::typed::Account::stored(other),
            crate::typed::Account::stored(&d.account),
            -d.debit,
        );
        e.cr_sub = subs;
        if currency_account {
            e = e.cr_cur(none);
        }
        if let Some(id) = item {
            e = e.dr_by_kind(&chart, [(kind, id)]);
        }
        e
    };
    e = e.content(d.content.clone()).line(line);
    set.entry(e);
    Ok(())
}

/// The calculator «Курсова різниця розрахунків» (`fx_settlement`): see the module
/// documentation.
pub struct DebtDifference;

/// One recorder of a contract key: what it moved the register by, whether it settles at the rate of
/// its date, and the lines of the calculator's own rows of the key on it.
#[derive(Debug)]
struct Step {
    recorder: Recorder,
    /// The primary movements of the key, signed (the register: debt − advance).
    primary: (Amount, Amount),
    /// All movements of the key except the calculator's own.
    moved: (Amount, Amount),
    settles: bool,
    /// The document moved an item outside the contract at its book value ([`DebtValue::Book`]:
    /// the overpayment a buyer demands back, moved to 685).
    moves_item: bool,
    /// The line of the recorder's primary movement of the key, which is also the line of the
    /// calculator's rows of the key on the recorder (the lines of each source are its own).
    line: i64,
    own_lines: Vec<i64>,
}

/// The settlement a marked recorder of a contract makes ([`KeyReplay::difference`]).
#[derive(Debug, Clone, Copy)]
struct Settled {
    uah: Amount,
    /// In the contract currency.
    cur: CurAmount,
}

impl Settled {
    fn zero(currency: Currency) -> Settled {
        Settled {
            uah: Amount::ZERO,
            cur: CurAmount::zero(currency),
        }
    }

    /// Adds a sum. A money side without a currency amount is a hryvnia holder, which settles nothing in
    /// the currency; a currency other than the contract's is an error.
    fn add(&mut self, uah: Amount, cur: Option<CurAmount>) -> Result<()> {
        self.uah += uah;
        if let Some(cur) = cur {
            self.cur = self.cur.checked_add(cur)?;
        }
        Ok(())
    }
}

/// The register balance of a contract key: the balance before the first replayed step (read once,
/// when a step needs it) plus what the steps moved it by.
struct RegisterBefore {
    start: Option<(Amount, Amount)>,
    /// What the replayed steps moved the key by so far (with the differences just booked).
    moved: (Amount, Amount),
}

/// A currency item outside the settlements of a contract: the account, its subconto, the
/// currency.
type Item = (String, [Option<String>; 3], Currency);

/// A money document that settles items from a holder: its key in the order of the run, the
/// recorder and what it left in the registers of the items.
type Marked = ((Moment, Id), (Recorder, DebtValue));

/// What one side of an entry moved an item by (debit − credit), as the balance of the ledger
/// counts it.
#[derive(Debug, Clone, Copy)]
struct ItemRow {
    moment: Moment,
    recorder: Id,
    /// The calculator's own row: rewritten when its recorder is replayed.
    own: bool,
    uah: Amount,
    /// In the item currency.
    cur: CurAmount,
}

/// The ledger of one item from `from` on, read once per run.
struct ItemLedger {
    from: Moment,
    /// The balance just before `from` (hryvnias, currency): read when a document needs it.
    start: Option<(Amount, Amount)>,
    /// Sides of entries on the item, in its currency, from `from` on, with the differences the run
    /// rewrote in place of the stored ones.
    rows: Vec<ItemRow>,
    /// The documents with a primary entry between the money and the item from `from` on (any
    /// currency): the candidates for a later settlement of it.
    money: Vec<(Moment, Id)>,
}

/// The items outside the settlements of contracts that a run of [`DebtDifference`] settles: the
/// balance of an item just before a document without reading its ledger for each document.
///
/// Documents are replayed in moment order, so an item is read from the first moment the run needs
/// it, and every rewrite of the run is at that moment or later. The balance read once before that
/// moment plus the rows after it (kept by [`ItemLedgers::forget_own`] and [`ItemLedgers::add_own`])
/// is therefore the ledger. An earlier moment, if it is ever needed, reads the item again.
#[derive(Default)]
struct ItemLedgers {
    ledgers: BTreeMap<Item, ItemLedger>,
    /// The mark of a money document ([`FX_DEBT`] on its `cash` movement), read once per run.
    marks: BTreeMap<Id, Option<Marked>>,
}

/// The query of an item: the account (with its sub-accounts) and the subconto it names.
fn item_query(item: &Item) -> [Option<String>; 3] {
    item.1.clone().map(|s| s.filter(|v| !v.is_empty()))
}

/// Whether a side of an entry is on the item (any currency): the account under the account of
/// the item and the subconto the item names.
fn on_item(chart: &crate::Chart, item: &Item, account: &str, subs: &[Option<String>; 3]) -> bool {
    chart.is_under(account, &item.0)
        && item_query(item)
            .iter()
            .zip(subs)
            .all(|(want, got)| want.as_ref().is_none_or(|w| got.as_ref() == Some(w)))
}

/// What the entry moved the item by in its currency (debit − credit; the sides without the item
/// currency are not in its balance, as `account_balance` by currency).
fn item_move(chart: &crate::Chart, item: &Item, e: &GlEntry) -> Option<(Amount, CurAmount)> {
    let mut moved: Option<(Amount, CurAmount)> = None;
    for (dr, account, subs, cur) in [
        (true, &e.dr, &e.dr_sub, e.dr_cur),
        (false, &e.cr, &e.cr_sub, e.cr_cur),
    ] {
        let Some(cur) = cur.filter(|c| c.currency() == item.2) else {
            continue;
        };
        if !on_item(chart, item, account, subs) {
            continue;
        }
        let (uah, cur) = if dr {
            (e.amount, cur)
        } else {
            (-e.amount, -cur)
        };
        moved = Some(match moved {
            // Both in the currency of the item (the filter above).
            Some((u, c)) => (u + uah, CurAmount::new(c.amount() + cur.amount(), item.2)),
            None => (uah, cur),
        });
    }
    moved
}

impl ItemLedgers {
    /// The ledger of `item` from `from` or earlier; it is read if the run has none that starts
    /// there.
    fn ledger(
        &mut self,
        tx: &DerivedTx<'_, '_>,
        org: &Id,
        chart: &crate::Chart,
        item: &Item,
        from: Moment,
    ) -> Result<&mut ItemLedger> {
        let fresh = self.ledgers.get(item).is_none_or(|l| l.from > from);
        if fresh {
            let q = EntryQuery {
                org: Some(*org),
                from: Some(from.date),
                account: Some(item.0.clone()),
                sub_filter: item_query(item),
                ..EntryQuery::default()
            };
            let own = tx.code();
            let (mut rows, mut money) = (Vec::new(), Vec::new());
            for e in tx.gl_entries(&q)? {
                if e.moment < from {
                    continue;
                }
                if e.source == "primary"
                    && (is_holder_money(chart, &e.entry.dr) || is_holder_money(chart, &e.entry.cr))
                {
                    money.push((e.moment, e.recorder_id));
                }
                if let Some((uah, cur)) = item_move(chart, item, &e.entry) {
                    rows.push(ItemRow {
                        moment: e.moment,
                        recorder: e.recorder_id,
                        own: e.source == own,
                        uah,
                        cur,
                    });
                }
            }
            self.ledgers.insert(
                item.clone(),
                ItemLedger {
                    from,
                    start: None,
                    rows,
                    money,
                },
            );
        }
        self.ledgers
            .get_mut(item)
            .ok_or_else(|| crate::error::Error::internal("статтю не прочитано"))
    }

    /// The balance of `item` just before `at` (hryvnias, currency): one read of the ledger per
    /// item and run, then the rows in memory.
    fn before(
        &mut self,
        tx: &DerivedTx<'_, '_>,
        org: &Id,
        chart: &crate::Chart,
        item: &Item,
        at: Moment,
    ) -> Result<(Amount, Amount)> {
        let ledger = self.ledger(tx, org, chart, item, at)?;
        let (mut uah, mut cur) = match ledger.start {
            Some(s) => s,
            None => {
                let (account, _, currency) = item;
                let mut q = AccountQuery::new(account).by_currency();
                for (n, s) in item_query(item).iter().enumerate() {
                    if let Some(s) = s {
                        q = q.sub(n, s);
                    }
                }
                let rows: Vec<AccBalanceRow> = tx
                    .account_balance(org, &q, MomentBound::Before(ledger.from))?
                    .into_iter()
                    .filter(|r| r.cur().is_some_and(|c| c.currency() == *currency))
                    .collect();
                let s = (
                    rows.iter().map(AccBalanceRow::net).sum(),
                    rows.iter()
                        .filter_map(AccBalanceRow::cur)
                        .map(|c| c.amount())
                        .sum(),
                );
                ledger.start = Some(s);
                s
            }
        };
        // The rows are in the currency of the item (`item_move`).
        for r in ledger.rows.iter().filter(|r| r.moment < at) {
            uah += r.uah;
            cur += r.cur.amount();
        }
        Ok((uah, cur))
    }

    /// The later documents that settle `item` from a money holder, from `from` on (`out` holds
    /// those the run already has).
    fn later(
        &mut self,
        tx: &DerivedTx<'_, '_>,
        org: &Id,
        chart: &crate::Chart,
        item: &Item,
        from: Moment,
        out: &mut BTreeMap<(Moment, Id), (Recorder, DebtValue)>,
    ) -> Result<()> {
        let candidates: Vec<(Moment, Id)> = self
            .ledger(tx, org, chart, item, from)?
            .money
            .iter()
            .filter(|(m, _)| *m >= from)
            .copied()
            .collect();
        for at in candidates {
            if out.contains_key(&at) {
                continue;
            }
            let mark = match self.marks.get(&at.1) {
                Some(mark) => *mark,
                None => {
                    let mark = Self::mark_of(tx, &at.1)?;
                    self.marks.insert(at.1, mark);
                    mark
                }
            };
            if let Some((k, v)) = mark {
                out.insert(k, v);
            }
        }
        Ok(())
    }

    /// The mark of a money document: its primary `cash` movement with [`FX_DEBT`].
    fn mark_of(tx: &DerivedTx<'_, '_>, recorder: &Id) -> Result<Option<Marked>> {
        for m in tx.recorder_movements(recorder)? {
            if m.source == "primary"
                && m.register == CASH_REGISTER
                && let Some(value) = DebtValue::of(&m)?
            {
                return Ok(Some(((m.moment, m.recorder_id), (m.recorder(), value))));
            }
        }
        Ok(None)
    }

    /// The calculator's own rows of `recorder` (at `at`) are deleted, so they are removed from
    /// every item.
    fn forget_own(&mut self, recorder: &Id, at: Moment) {
        for l in self.ledgers.values_mut() {
            l.rows.retain(|r| !(r.own && r.recorder == *recorder));
            // A rewrite before the balance read: read it again (the run goes in moment order, so
            // this does not happen).
            if at < l.from {
                l.start = None;
            }
        }
    }

    /// The calculator's newly written entry `e` of `recorder` (at `at`) joins every item it is on.
    fn add_own(&mut self, chart: &crate::Chart, recorder: &Id, at: Moment, e: &GlEntry) {
        for (item, l) in &mut self.ledgers {
            let Some((uah, cur)) = item_move(chart, item, e) else {
                continue;
            };
            if at < l.from {
                l.start = None;
                continue;
            }
            let n = l.rows.partition_point(|r| r.moment <= at);
            l.rows.insert(
                n,
                ItemRow {
                    moment: at,
                    recorder: *recorder,
                    own: true,
                    uah,
                    cur,
                },
            );
        }
    }
}

/// `query` through the last moment of `span`, when it has one (`platform::ledger::cutoff`).
fn bounded(query: MovementQuery, span: Span) -> MovementQuery {
    match span.through {
        Some(through) => query.through(MomentBound::Through(through)),
        None => query,
    }
}

/// The movements of a contract key joined by recorder in moment order, and whether any of them keeps
/// a currency amount: a hryvnia contract keeps `curAmount` = `amount` in the register, and such a
/// key is not read further (the contract currency is a read of the catalog).
fn steps_of(movements: &[StoredMovement], own: &str) -> Result<(Vec<Step>, bool)> {
    let f = SettlementRecord::F;
    let mut steps: BTreeMap<(Moment, Id), Step> = BTreeMap::new();
    let mut in_currency = false;
    for m in movements {
        let step = steps
            .entry((m.moment, m.recorder_id))
            .or_insert_with(|| Step {
                recorder: m.recorder(),
                primary: (Amount::ZERO, Amount::ZERO),
                moved: (Amount::ZERO, Amount::ZERO),
                settles: false,
                moves_item: false,
                line: i64::MAX,
                own_lines: Vec::new(),
            });
        if m.source == own {
            step.own_lines.push(m.line_no);
            continue;
        }
        let (uah, cur) = (
            m.row.amount(f.amount.name())?,
            m.row.amount(f.cur_amount.name())?,
        );
        let (uah, cur) = if m.sign < 0 { (-uah, -cur) } else { (uah, cur) };
        in_currency |= uah != cur;
        step.moved = (step.moved.0 + uah, step.moved.1 + cur);
        if m.source == "primary" {
            step.primary = (step.primary.0 + uah, step.primary.1 + cur);
            step.line = step.line.min(m.line_no);
            match DebtValue::of(m)? {
                Some(DebtValue::Rate) => step.settles = true,
                Some(DebtValue::Book) => step.moves_item = true,
                None => {}
            }
        }
    }
    Ok((steps.into_values().collect(), in_currency))
}

/// The replay of one contract key: its accounts and its register balance just before the next step.
struct KeyReplay<'a> {
    org: &'a Id,
    key: SettlementKey,
    currency: Currency,
    /// The moment of the change.
    from: Moment,
    accounts: SideAccounts,
    chart: crate::Chart,
    register: RegisterBefore,
}

impl KeyReplay<'_> {
    /// Books the difference of a step that settles at the rate of its date, with the hryvnia-only
    /// movement of the register.
    fn settle(&mut self, tx: &mut DerivedTx<'_, '_>, step: &Step, refs: &mut Refs) -> Result<()> {
        let Some(d) = self.difference(tx, step)?.filter(|d| !d.debit.is_zero()) else {
            return Ok(());
        };
        let line = step.line;
        let mut set = MovementSet::new();
        let date = step.recorder.moment.date;
        book_difference(tx, &mut set, self.org, date, refs, &d, line)?;
        // The register mirrors the hryvnias of the item: «нам винні» (customer) grows with a debit
        // of the receivable, «ми винні» (supplier) with a credit of the payable.
        let grows = match self.key.side {
            Side::Customer => d.debit.is_positive(),
            Side::Supplier => d.debit.is_negative(),
        };
        let delta = d.debit.abs();
        let f = SettlementRecord::F;
        set.movement(
            RegMovement::new(SettlementRecord::CODE, if grows { 1 } else { -1 })
                .dim(f.counterparty.name(), self.key.counterparty)
                .dim(f.contract.name(), self.key.contract)
                .dim(f.side.name(), self.key.side.code())
                .amount(f.amount.name(), delta)
                .amount(f.cur_amount.name(), Amount::ZERO)
                .amount(f.vat_amount.name(), Amount::ZERO)
                .line(line),
        );
        self.register.moved.0 += if grows { delta } else { -delta };
        for e in &set.gl {
            tx.insert_gl_entry(&step.recorder, e, &self.chart)?;
        }
        for m in &set.regs {
            tx.insert_movement(&step.recorder, m)?;
        }
        Ok(())
    }

    /// The register balance (hryvnias, contract currency) just before the current step.
    fn register_before(&mut self, tx: &DerivedTx<'_, '_>) -> Result<(Amount, CurAmount)> {
        let start = match self.register.start {
            Some(s) => s,
            None => {
                let f = SettlementRecord::F;
                let row = tx.balance_total(
                    SettlementRecord::CODE,
                    self.org,
                    MomentBound::Before(self.from),
                    &self.key.filter(),
                )?;
                let s = (
                    row.amount(f.amount.name())?,
                    row.amount(f.cur_amount.name())?,
                );
                self.register.start = Some(s);
                s
            }
        };
        let moved = self.register.moved;
        Ok((start.0 + moved.0, self.in_currency(start.1 + moved.1)))
    }

    fn in_currency(&self, number: Amount) -> CurAmount {
        CurAmount::new(number, self.currency)
    }

    /// The difference of a step that settles at the rate of its date, from its own entries (the
    /// split `settlement_split` left) and the balance just before it.
    fn difference(&mut self, tx: &DerivedTx<'_, '_>, step: &Step) -> Result<Option<Difference>> {
        let ledger = Position::at(
            tx,
            self.org,
            &self.accounts,
            self.key,
            MomentBound::Before(step.recorder.moment),
        )?;
        let (debt, advance, into_advance) = self.settled_by_money(tx, &step.recorder.id)?;
        if debt.cur.is_positive() {
            self.of_debt(ledger, debt).map(Some)
        } else if advance.uah.is_positive() {
            self.of_advance_refund(tx, ledger, advance)
        } else if into_advance
            && debt.uah.is_zero()
            && acts_on(
                tx,
                self.org,
                &ADVANCE_BESIDE_DEBT,
                step.recorder.moment.date,
            )?
        {
            Ok(None)
        } else {
            self.of_return(tx, ledger, step)
        }
    }

    /// The money of the document against the debt and the advance accounts of the key, in the
    /// direction that settles them, and whether any of it made a new advance instead. A commission
    /// that an intermediary kept of the payment settles the debt with the money: the buyer paid the
    /// whole sum ([`Self::commission_kept`]).
    fn settled_by_money(
        &self,
        tx: &DerivedTx<'_, '_>,
        recorder: &Id,
    ) -> Result<(Settled, Settled, bool)> {
        let contract = self.key.subs();
        let (mut into_advance, mut by_money) = (false, false);
        let (mut debt, mut advance) = (Settled::zero(self.currency), Settled::zero(self.currency));
        for s in tx.recorder_entries(recorder)? {
            if s.source != "primary" {
                continue;
            }
            let e = &s.entry;
            for (money_dr, item, subs, money_cur) in [
                (true, &e.cr, &e.cr_sub, e.dr_cur),
                (false, &e.dr, &e.dr_sub, e.cr_cur),
            ] {
                let money = if money_dr { &e.dr } else { &e.cr };
                if !is_holder_money(&self.chart, money)
                    || !self.accounts.is_key(item, subs, &contract)
                {
                    continue;
                }
                by_money = true;
                let is_debt = self.accounts.debt_accounts.contains(item.as_str());
                if self.money_in_settles(is_debt) != money_dr {
                    into_advance |= !is_debt;
                    continue;
                }
                let part = if is_debt { &mut debt } else { &mut advance };
                part.add(e.amount, money_cur)?;
            }
        }
        if by_money {
            let commission = self.commission_kept(tx, recorder)?;
            debt.add(commission.uah, Some(commission.cur))?;
        }
        Ok((debt, advance, into_advance))
    }

    /// Whether money in settles the debt (`is_debt`) or the advance, and money out the other one: for
    /// customers, money in settles the debt; for suppliers, the advance.
    fn money_in_settles(&self, is_debt: bool) -> bool {
        match self.key.side {
            Side::Customer => is_debt,
            Side::Supplier => !is_debt,
        }
    }

    /// The part of the debt of a buyer that `recorder` settles with an expense: the commission kept of
    /// the payment. It counts only beside money, for a return has an expense and no money.
    fn commission_kept(&self, tx: &DerivedTx<'_, '_>, recorder: &Id) -> Result<Settled> {
        let mut kept = Settled::zero(self.currency);
        if self.key.side != Side::Customer {
            return Ok(kept);
        }

        let contract = self.key.subs();
        for s in tx.recorder_entries(recorder)? {
            let e = &s.entry;
            let of_debt = s.source == "primary"
                && self.accounts.debt_accounts.contains(e.cr.as_str())
                && self.accounts.is_key(&e.cr, &e.cr_sub, &contract);
            let expense = !is_holder_money(&self.chart, &e.dr)
                && !self.accounts.debt_accounts.contains(e.dr.as_str())
                && !self.accounts.advance_accounts.contains(e.dr.as_str());
            if let Some(cur) = e.cr_cur.filter(|_| of_debt && expense) {
                kept.add(e.amount, Some(cur))?;
            }
        }
        Ok(kept)
    }

    /// A payment of the debt: the settled part against its book value (П(С)БО 21 п. 8).
    fn of_debt(&self, ledger: Position, paid: Settled) -> Result<Difference> {
        let code = self.currency.as_str();
        let diff = settlements::fx::settled_difference(
            ledger.debt_uah,
            ledger.debt_cur,
            paid.uah,
            paid.cur,
        )?;
        let mut content =
            format!("Курсова різниця при погашенні заборгованості в {code} на дату розрахунку");
        if paid.cur.checked_cmp(ledger.debt_cur)?.is_lt() {
            content.push_str(&format!(
                ": погашено {} {code} з {} {code} боргу; балансова оцінка погашеної частини {} = {} × {} / {} (середня оцінка боргу за договором), за курсом дня {}",
                kernel::format_amount_ua(paid.cur.amount()),
                kernel::format_amount_ua(ledger.debt_cur.amount()),
                kernel::format_amount_ua(paid.uah - diff),
                kernel::format_amount_ua(ledger.debt_uah),
                kernel::format_amount_ua(paid.cur.amount()),
                kernel::format_amount_ua(ledger.debt_cur.amount()),
                kernel::format_amount_ua(paid.uah),
            ));
        }
        Ok(self.on(&self.accounts.debt, diff, content))
    }

    /// A refund of an advance: the advance leaves at its historical value (П(С)БО 21 п. 6). Its
    /// currency amount is implied by the register (the advance accounts keep none).
    fn of_advance_refund(
        &mut self,
        tx: &DerivedTx<'_, '_>,
        ledger: Position,
        refunded: Settled,
    ) -> Result<Option<Difference>> {
        let (_, register_cur) = self.register_before(tx)?;
        let refunded = Valued::new(refunded.cur, refunded.uah)
            .ok_or_else(|| Error::internal("аванс у гривнях: курсова різниця не обчислюється"))?;
        let d = settlements::fx::advance_refund_difference(
            self.key.side,
            &self.accounts.advance,
            ledger.advance_uah,
            ledger.debt_cur.checked_sub(register_cur)?,
            refunded,
        )?;
        let code = self.currency.as_str();
        Ok(d.map(|d| {
            let diff = match self.key.side {
                Side::Customer => d.amount,
                Side::Supplier => -d.amount,
            };
            let content = format!(
                "Курсова різниця при поверненні авансу в {code} (аванс — за курсом дати отримання)"
            );
            self.on(&self.accounts.advance, diff, content)
        }))
    }

    /// A return or a decrease of the price: the movement of the register settles the debt; its part
    /// above the debt is an advance (a claim) at the rate of the document.
    fn of_return(
        &mut self,
        tx: &DerivedTx<'_, '_>,
        ledger: Position,
        step: &Step,
    ) -> Result<Option<Difference>> {
        let moved = Valued::new(self.in_currency(-step.primary.1), -step.primary.0);
        let Some(moved) = moved.filter(|t| t.cur().is_positive()) else {
            return Ok(None);
        };
        let (register_uah, register_cur) = self.register_before(tx)?;
        let code = self.currency.as_str();
        let rate = tx.rate(code, step.recorder.moment.date)?;
        let rate = kernel::FxRate::entered(self.currency, rate)
            .map_err(|e| Error::validation(e.to_string()))?;
        let at_rate = Valued::new(moved.cur(), rate.convert(moved.cur())?).ok_or_else(|| {
            Error::internal("повернення у гривнях: курсова різниця не обчислюється")
        })?;
        let balance = Balance {
            ledger: Some(LedgerParts {
                debt_uah: ledger.debt_uah,
                debt_cur: ledger.debt_cur,
                advance_uah: ledger.advance_uah,
                advance_cur: ledger.debt_cur.checked_sub(register_cur)?,
            }),
            ..Balance::of_register(register_uah, register_cur)
        };
        let excess = settlements::return_excess_in(balance, at_rate)?;
        let diff = settlements::fx::return_difference(balance, moved, excess)?;
        let settled = moved.checked_sub(excess)?;
        let content = format!(
            "Курсова різниця погашеної документом частини боргу в {code} на дату документа: {} {code} з балансовою оцінкою {}, у документі {}",
            kernel::format_amount_ua(settled.cur().amount()),
            kernel::format_amount_ua(settled.uah() - diff),
            kernel::format_amount_ua(settled.uah()),
        );
        Ok(Some(self.on(&self.accounts.debt, diff, content)))
    }

    /// The difference `diff` in the register of the key (the change of its hryvnias: debt −
    /// advance) on `account`.
    fn on(&self, account: &str, diff: Amount, content: String) -> Difference {
        // For customers the register is the debit of the accounts, for suppliers their credit.
        let debit = match self.key.side {
            Side::Customer => diff,
            Side::Supplier => -diff,
        };
        Difference {
            account: account.to_string(),
            subs: [
                Some(self.key.counterparty.to_string()),
                Some(self.key.contract.to_string()),
                None,
            ],
            contract: Some(self.key.contract.id()),
            currency: self.currency,
            debit,
            content,
        }
    }
}

impl DebtDifference {
    /// Replays a contract key over `span`. The items of its counterparty's 685 that the documents of
    /// the key moved join `items`.
    fn rebuild_contract(
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        key: SettlementKey,
        span: Span,
        refs: &mut Refs,
        items: &mut BTreeMap<Item, Moment>,
    ) -> Result<()> {
        let from = span.from;
        let movements = tx.movements(&bounded(
            MovementQuery::new(SettlementRecord::CODE, *org)
                .filter(key.filter())
                .after(MomentBound::Before(from)),
            span,
        ))?;
        let own = tx.code().to_string();
        let (steps, in_currency) = steps_of(&movements, &own)?;
        if !in_currency && steps.iter().all(|s| s.own_lines.is_empty()) {
            return Ok(());
        }
        // The overpayment the buyer demanded back is on the contract's 685, so its refunds follow a
        // back-dated change of the demand.
        let currency = super::contract_currency_of(tx, &key.contract.id())?;
        if key.side == Side::Customer && currency.is_foreign() && steps.iter().any(|s| s.moves_item)
        {
            let subs = [
                Some(key.counterparty.to_string()),
                Some(key.contract.to_string()),
                None,
            ];
            let account = crate::accounting::chart::acc::OTHER_CREDITORS.code();
            let at = items
                .entry((account.to_string(), subs, currency))
                .or_insert(from);
            *at = (*at).min(from);
        }
        if steps.iter().all(|s| !s.settles && s.own_lines.is_empty()) {
            return Ok(());
        }

        // The party's settlement accounts: a nonresident is on 362 / 632, a domestic party (even
        // under a contract in a currency) on 361 / 631 (`settlements::foreign_accounts`); all four
        // are currency accounts of the chart.
        let party = settlements::foreign_accounts(tx, &key.counterparty.id())?;
        let accounts = SideAccounts::resolve(tx, org, from.date, key.side, party)?;
        let chart = refs.chart(tx)?;
        let differs =
            currency.is_foreign() && chart.get(&accounts.debt).is_some_and(|a| a.currency);
        let mut replay = KeyReplay {
            org,
            key,
            currency,
            from,
            accounts,
            chart,
            register: RegisterBefore {
                start: None,
                moved: (Amount::ZERO, Amount::ZERO),
            },
        };
        for step in &steps {
            for line in &step.own_lines {
                tx.delete_movements(&step.recorder.id, Some(*line))?;
                tx.delete_gl_entries(&step.recorder.id, Some(*line))?;
            }
            if step.settles && differs {
                replay.settle(tx, step, refs)?;
            }
            let moved = &mut replay.register.moved;
            *moved = (moved.0 + step.moved.0, moved.1 + step.moved.1);
        }
        Ok(())
    }

    /// The marked recorders of a money holder in a foreign currency from `from`: what their money
    /// settles outside the settlements of a contract.
    fn holder_recorders(
        tx: &DerivedTx<'_, '_>,
        org: &Id,
        key: &DimKey,
        span: Span,
        out: &mut BTreeMap<(Moment, Id), (Recorder, DebtValue)>,
    ) -> Result<()> {
        let kind = match key.dim(0) {
            Some("BANK") => HolderKind::Bank,
            Some("CASH") => HolderKind::Cash,
            _ => return Ok(()),
        };
        let (Some(account), Some(code)) = (key.dim(1), key.dim(2)) else {
            return Ok(());
        };
        if !super::is_foreign(code) {
            return Ok(());
        }
        let f = CashRecord::F;
        let filter = DimFilter::new()
            .eq(f.kind.name(), kind.code())
            .eq(f.account.name(), account)
            .eq(f.currency.name(), code);
        for m in tx.movements(&bounded(
            MovementQuery::new(CASH_REGISTER, *org)
                .filter(filter)
                .after(MomentBound::Before(span.from)),
            span,
        ))? {
            if m.source != "primary" {
                continue;
            }
            if let Some(value) = DebtValue::of(&m)? {
                out.insert((m.moment, m.recorder_id), (m.recorder(), value));
            }
        }
        Ok(())
    }

    /// Rewrites the differences of a marked money document: one per currency item its money
    /// settles. The items it settled are returned with the moment of the document.
    fn settle_items(
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        recorder: &Recorder,
        value: DebtValue,
        refs: &mut Refs,
        ledgers: &mut ItemLedgers,
    ) -> Result<Vec<Item>> {
        tx.delete_gl_entries(&recorder.id, None)?;
        tx.delete_movements(&recorder.id, None)?;
        ledgers.forget_own(&recorder.id, recorder.moment);
        let chart = refs.chart(tx)?;
        let entries: Vec<StoredGlEntry> = tx
            .recorder_entries(&recorder.id)?
            .into_iter()
            .filter(|e| e.source == "primary")
            .collect();
        let mut out = Vec::new();
        for (line, (item, paid)) in (1_i64..).zip(paid_items(&chart, &entries)?) {
            // The balance of the item just before the document ([`ItemLedgers`]), with what the
            // document itself added to it.
            let before = ledgers.before(tx, org, &chart, &item, recorder.moment)?;
            let added = added_by_document(&chart, &entries, &item)?;
            let net = (
                before.0 + added.0,
                CurAmount::new(before.1, item.2).checked_add(added.1)?,
            );
            // The debt the money settles: a credit balance for an expense, a debit one for an
            // income.
            let debt = if paid.expense { (-net.0, -net.1) } else { net };
            let mut diff = settlements::fx::settled_difference(debt.0, debt.1, paid.uah, paid.cur)?;
            // The register of the item took its book value already (a financial contract), so the
            // item's ledger follows what the document moved the register by, the book value it
            // settled (the register is not replayed: the two stay equal even when an earlier
            // month-end revaluation is undone).
            if value == DebtValue::Book
                && let Some(target) = Self::register_debit(tx, org, recorder, &item, refs)?
            {
                let debit = target - posted_debit(&entries, &item);
                diff = if paid.expense { -debit } else { debit };
            }
            if !diff.is_zero() {
                let d = item_difference(&chart, &item, &paid, debt, diff)?;
                let mut set = MovementSet::new();
                book_difference(tx, &mut set, org, recorder.moment.date, refs, &d, line)?;
                if value == DebtValue::Rate {
                    Self::register_side(tx, org, recorder, &d, line, refs, &mut set)?;
                }
                for e in &set.gl {
                    tx.insert_gl_entry(recorder, e, &chart)?;
                    ledgers.add_own(&chart, &recorder.id, recorder.moment, e);
                }
                for m in &set.regs {
                    tx.insert_movement(recorder, m)?;
                }
            }
            out.push(item);
        }
        Ok(out)
    }

    /// How the document's own movements changed the register that keeps `item` (the mirror of its
    /// account), as the change of the item's debit; `None` if the item is in no register.
    fn register_debit(
        tx: &DerivedTx<'_, '_>,
        org: &Id,
        recorder: &Recorder,
        (account, subs, _): &Item,
        refs: &mut Refs,
    ) -> Result<Option<Amount>> {
        if refs.registers.is_none() {
            refs.registers = Some(crate::register_side::RegisterAccounts::load(
                tx,
                org,
                recorder.moment.date,
            )?);
        }
        let Some(registers) = refs.registers.as_ref() else {
            return Ok(None);
        };
        // A debit of one hryvnia on the item: the register key, the resource of the hryvnias and
        // whether a debit raises the register.
        let one = Amount::from_int(1);
        let probe = crate::register_side::register_movement(
            tx,
            registers,
            crate::register_side::Side {
                account,
                subs,
                row: None,
                net: one,
                qty: None,
                cur: crate::platform::integrity::SideCur::Difference,
            },
            crate::register_side::OtherSide::account(
                crate::accounting::chart::acc::OPERATING_EXCHANGE_GAINS.code(),
            ),
            recorder.id,
        )?;
        let Some(p) = probe.into_iter().next() else {
            return Ok(None);
        };
        let Some(hryvnias) = p.values.iter().find_map(|(n, v)| match v {
            crate::registers::ResValue::Amount(a) if *a == one => Some(n.clone()),
            crate::registers::ResValue::Amount(_)
            | crate::registers::ResValue::Qty(_)
            | crate::registers::ResValue::Int(_) => None,
        }) else {
            return Ok(None);
        };
        let mut change = Amount::ZERO;
        for m in tx.recorder_movements(&recorder.id)? {
            if m.source != "primary"
                || m.register != p.register
                || !p.dims.iter().all(|(n, v)| m.row.dim(n) == Some(v.as_str()))
            {
                continue;
            }
            let a = m.row.amount(&hryvnias)?;
            change += if m.sign > 0 { a } else { -a };
        }
        Ok(Some(if p.sign > 0 { change } else { -change }))
    }

    /// The difference movement of the register that keeps the item (`settlements` for an account of
    /// 36, 37, 63, 68 by its subconto, `accountable` for 372), because a document moved the item
    /// there at the rate of its date ([`DebtValue::Rate`]).
    fn register_side(
        tx: &DerivedTx<'_, '_>,
        org: &Id,
        recorder: &Recorder,
        d: &Difference,
        line: i64,
        refs: &mut Refs,
        set: &mut MovementSet,
    ) -> Result<()> {
        if refs.registers.is_none() {
            refs.registers = Some(crate::register_side::RegisterAccounts::load(
                tx,
                org,
                recorder.moment.date,
            )?);
        }
        let Some(registers) = refs.registers.as_ref() else {
            return Ok(());
        };
        let side = crate::register_side::Side {
            account: &d.account,
            subs: &d.subs,
            row: None,
            net: d.debit,
            qty: None,
            cur: crate::platform::integrity::SideCur::Difference,
        };
        for m in crate::register_side::register_movement(
            tx,
            registers,
            side,
            crate::register_side::OtherSide::account(
                crate::accounting::chart::acc::OPERATING_EXCHANGE_GAINS.code(),
            ),
            recorder.id,
        )? {
            if !REGISTERS.contains(&m.register.as_str()) {
                return Err(crate::error::Error::business(format!(
                    "Рахунок {} веде регістр «{}» модуля: курсову різницю за ним рахує документ модуля, а не «Інша операція» — проведіть розрахунок документом модуля",
                    d.account, m.register
                )));
            }
            set.movement(m.line(line));
        }
        Ok(())
    }
}

/// The money of a document that settles one item.
struct PaidItem {
    uah: Amount,
    /// In the currency of the item.
    cur: CurAmount,
    /// The money goes out, that is, a liability is settled.
    expense: bool,
}

/// The currency items that the document's money is posted against.
fn paid_items(chart: &crate::Chart, entries: &[StoredGlEntry]) -> Result<BTreeMap<Item, PaidItem>> {
    let mut paid: BTreeMap<Item, PaidItem> = BTreeMap::new();
    for s in entries {
        let e = &s.entry;
        for (money_dr, item, subs, cur) in [
            (true, &e.cr, &e.cr_sub, e.dr_cur),
            (false, &e.dr, &e.dr_sub, e.cr_cur),
        ] {
            let money = if money_dr { &e.dr } else { &e.cr };
            if !is_holder_money(chart, money)
                || super::activity::is_money(chart, item)
                || !chart.get(item).is_some_and(|a| a.currency)
            {
                continue;
            }
            let Some(cur) = cur.filter(|c| c.currency().is_foreign()) else {
                continue;
            };
            let entry = paid
                .entry((item.to_string(), subs.clone(), cur.currency()))
                .or_insert(PaidItem {
                    uah: Amount::ZERO,
                    cur: CurAmount::zero(cur.currency()),
                    expense: !money_dr,
                });
            entry.uah += e.amount;
            entry.cur = entry.cur.checked_add(cur)?;
        }
    }
    Ok(paid)
}

/// What the document itself added to `item` (debit − credit, in hryvnias and in the currency)
/// before its money settles it: the interest a repayment accrues up to its date, ЦКУ ст. 534.
fn added_by_document(
    chart: &crate::Chart,
    entries: &[StoredGlEntry],
    (account, subs, currency): &Item,
) -> Result<(Amount, CurAmount)> {
    let (mut uah, mut cur) = (Amount::ZERO, CurAmount::zero(*currency));
    for s in entries {
        let e = &s.entry;
        if is_holder_money(chart, &e.dr) || is_holder_money(chart, &e.cr) {
            continue;
        }
        for (dr, acc, side_subs, side_cur) in [
            (true, &e.dr, &e.dr_sub, e.dr_cur),
            (false, &e.cr, &e.cr_sub, e.cr_cur),
        ] {
            if acc != account || side_subs != subs {
                continue;
            }
            // A side without the currency of the item adds hryvnias only.
            let side_cur = match side_cur.filter(|c| c.currency() == *currency) {
                Some(c) => c,
                None => CurAmount::zero(*currency),
            };
            if dr {
                uah += e.amount;
                cur = cur.checked_add(side_cur)?;
            } else {
                uah -= e.amount;
                cur = cur.checked_sub(side_cur)?;
            }
        }
    }
    Ok((uah, cur))
}

/// What the document's entries moved the debit of `item` by.
fn posted_debit(entries: &[StoredGlEntry], (account, subs, _): &Item) -> Amount {
    let mut debit = Amount::ZERO;
    for s in entries {
        let e = &s.entry;
        if e.dr == *account && e.dr_sub == *subs {
            debit += e.amount;
        }
        if e.cr == *account && e.cr_sub == *subs {
            debit -= e.amount;
        }
    }
    debit
}

/// The difference `diff` of an item of which the money `paid` settled a part; `debt` is the item
/// just before the money (hryvnias, currency).
fn item_difference(
    chart: &crate::Chart,
    (account, subs, currency): &Item,
    paid: &PaidItem,
    debt: (Amount, CurAmount),
    diff: Amount,
) -> Result<Difference> {
    let contract = match chart
        .get(account)
        .and_then(|a| a.subconto.iter().position(|k| k == Contract::CODE))
        .and_then(|n| subs.get(n)?.as_deref())
        .filter(|s| !s.is_empty())
    {
        Some(s) => Some(Id::parse(s)?),
        None => None,
    };
    let code = currency.as_str();
    let (settled, partial) = if paid.cur.checked_cmp(debt.1)?.is_lt() {
        let of_debt = format!(
            " з {} {code} (середня оцінка {})",
            kernel::format_amount_ua(debt.1.amount()),
            kernel::format_amount_ua(debt.0)
        );
        (paid.cur, of_debt)
    } else {
        (debt.1, String::new())
    };
    Ok(Difference {
        account: account.clone(),
        subs: subs.clone(),
        contract,
        currency: *currency,
        // The item keeps `diff` too much on the side of the money (an expense debited it, an income
        // credited it): the difference moves it back.
        debit: if paid.expense { -diff } else { diff },
        content: format!(
            "Курсова різниця при погашенні заборгованості в {code} на дату розрахунку (рах. {account}): погашено {} {code}{partial} з балансовою оцінкою {}, за курсом дня {}",
            kernel::format_amount_ua(settled.amount()),
            kernel::format_amount_ua(paid.uah - diff),
            kernel::format_amount_ua(paid.uah),
        ),
    })
}

/// The first document after the change of `item` whose money settles it ([`FX_DEBT`] on its `cash`
/// movement).
fn first_settlement(
    read: &crate::ctx::ReadCtx<'_>,
    item: &crate::ctx::ItemTouch,
) -> Result<Option<Id>> {
    let chart = read.chart()?;
    let of_item = |c: Option<CurAmount>| {
        c.is_some_and(|c| c.currency().as_str() == item.currency && !c.is_zero())
    };
    let mut entries = read.gl_entries(&EntryQuery {
        org: Some(item.org),
        from: Some(item.moment.date),
        account: Some(item.account.clone()),
        sub_filter: item.subs.clone(),
        source: Some(MovementSource::PRIMARY),
        ..EntryQuery::default()
    })?;
    entries.retain(|e| {
        let g = &e.entry;
        e.moment > item.moment
            && ((is_holder_money(&chart, &g.dr) && of_item(g.cr_cur))
                || (is_holder_money(&chart, &g.cr) && of_item(g.dr_cur)))
    });
    entries.sort_by_key(|e| (e.moment, e.id));
    for e in entries {
        for m in read.recorder_movements(&e.recorder_id)? {
            if m.register == CASH_REGISTER && m.source == "primary" && DebtValue::of(&m)?.is_some()
            {
                return Ok(Some(e.recorder_id));
            }
        }
    }
    Ok(None)
}

/// Whether an account holds a money holder's money: cash (30) or bank accounts (31).
fn is_holder_money(chart: &crate::Chart, account: &str) -> bool {
    [
        crate::accounting::chart::acc::CASH.code(),
        crate::accounting::chart::acc::BANK_ACCOUNTS.code(),
    ]
    .iter()
    .any(|m| chart.is_under(account, m))
}

impl Calculator for DebtDifference {
    fn code(&self) -> &str {
        CODE
    }

    /// What it reads besides the books (`Calculator::reads`): the classes that its runs read; every
    /// run is checked against them.
    fn reads(&self) -> crate::calc::Reads {
        crate::calc::Reads {
            info: &[
                "accounting_policy",
                "exchange_rate",
                crate::accounting::rule_start::RULE_START,
            ],
            cards: &["contract", "counterparty"],
            posted_cards: &["currency", "expense_item", "income_item"],
            tables: &[],
            document_tables: &[],
        }
    }

    fn label(&self) -> Option<&str> {
        Some(super::money::SOURCE_LABEL)
    }

    fn watches(&self) -> &[&str] {
        &[SettlementRecord::CODE, CASH_REGISTER]
    }

    /// The currency items it settles from a money holder that no watched register keeps: an accrual
    /// on 685 or 377 entered back-dated changes the book value before the later payments.
    fn watches_items(&self) -> &[&'static str] {
        ITEMS
    }

    /// The first document from the change on whose money settles the item: its replay brings the
    /// later ones ([`ItemLedgers::later`]).
    fn item_recorder(
        &self,
        read: &crate::ctx::ReadCtx<'_>,
        item: &crate::ctx::ItemTouch,
    ) -> Result<Option<Id>> {
        first_settlement(read, item)
    }

    /// `settlement_split` splits a payment into the debt and the advance: it rewrites the entries
    /// of the document in the same round, and the difference reads them.
    fn after(&self) -> &[&'static str] {
        &[settlements::split::CODE]
    }

    /// The difference on the item against 714 / 945 (744 / 974) and the hryvnia-only movement of
    /// the item's register (`settlements`, `accountable`).
    fn writes(&self) -> Writes {
        Writes {
            registers: REGISTERS,
            accounts: ACCOUNTS,
            ..Writes::NOTHING
        }
    }

    fn recalc(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        keys: &[DimKey],
        from: Moment,
    ) -> Result<()> {
        let keys: Vec<(DimKey, Span)> = keys
            .iter()
            .map(|k| {
                (
                    k.clone(),
                    Span {
                        from,
                        through: None,
                    },
                )
            })
            .collect();
        self.recalc_spans(tx, org, &keys)
    }

    fn recalc_keys(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        keys: &[(DimKey, Moment)],
    ) -> Result<()> {
        let keys: Vec<(DimKey, Span)> = keys
            .iter()
            .map(|(k, from)| {
                (
                    k.clone(),
                    Span {
                        from: *from,
                        through: None,
                    },
                )
            })
            .collect();
        self.recalc_spans(tx, org, &keys)
    }

    /// The documents of a key are replayed in moment order, each against the books before it, so a
    /// span reads the documents of its key up to its last moment (an item they settle still brings
    /// its later settlements from other holders).
    fn replays_spans(&self) -> bool {
        true
    }

    /// Keys are independent: each is replayed from its own moment; the items outside contracts
    /// follow the moment order of the documents that settle them.
    fn recalc_spans(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        keys: &[(DimKey, Span)],
    ) -> Result<()> {
        let mut refs = Refs::default();
        let mut items: BTreeMap<Item, Moment> = BTreeMap::new();
        let mut recorders: BTreeMap<(Moment, Id), (Recorder, DebtValue)> = BTreeMap::new();
        for (key, span) in keys {
            if key.register == SettlementRecord::CODE {
                let Some(key) = SettlementKey::of(key)? else {
                    continue;
                };
                Self::rebuild_contract(tx, org, key, *span, &mut refs, &mut items)?;
            } else {
                Self::holder_recorders(tx, org, key, *span, &mut recorders)?;
            }
        }
        let mut ledgers = ItemLedgers::default();
        if !items.is_empty() {
            let chart = refs.chart(tx)?;
            for (item, from) in &items {
                ledgers.later(tx, org, &chart, item, *from, &mut recorders)?;
            }
        }
        // In moment order; a settled item brings the later settlements of it from other holders.
        let mut done: BTreeSet<(Moment, Id)> = BTreeSet::new();
        while let Some((at, (recorder, value))) = recorders.pop_first() {
            if !done.insert(at) {
                continue;
            }
            for item in Self::settle_items(tx, org, &recorder, value, &mut refs, &mut ledgers)? {
                let mut later = BTreeMap::new();
                let chart = refs.chart(tx)?;
                ledgers.later(tx, org, &chart, &item, at.0, &mut later)?;
                for (k, v) in later {
                    if k > at && !done.contains(&k) {
                        recorders.entry(k).or_insert(v);
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounting::chart::acc;

    fn chart() -> crate::Chart {
        crate::Chart::from_accounts(crate::accounts::chart_291())
    }

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn usd(s: &str) -> CurAmount {
        CurAmount::new(a(s), Currency::USD)
    }

    fn item(account: &str, cp: &str) -> Item {
        (
            account.to_string(),
            [Some(cp.to_string()), None, None],
            Currency::USD,
        )
    }

    fn subs(cp: &str, contract: &str) -> [Option<String>; 3] {
        [Some(cp.to_string()), Some(contract.to_string()), None]
    }

    #[test]
    fn an_entry_moves_the_item_by_its_side_in_the_currency() {
        let chart = chart();
        let x = item(acc::OTHER_CREDITORS.code(), "cp");
        // Дт 685 Кт 312: the money settles a credit balance, the item's debit.
        let mut e = GlEntry::new(
            acc::OTHER_CREDITORS.code(),
            acc::BANK_FOREIGN.code(),
            a("4150"),
        )
        .dr_cur(usd("100"));
        e.dr_sub = subs("cp", "c1");
        assert_eq!(item_move(&chart, &x, &e), Some((a("4150"), usd("100"))));
        // Дт 945 Кт 685: the difference, in hryvnias only, with the currency named without an
        // amount.
        let mut e = GlEntry::new(
            acc::OPERATING_EXCHANGE_LOSSES.code(),
            acc::OTHER_CREDITORS.code(),
            a("30"),
        )
        .cr_cur(CurAmount::zero(Currency::USD));
        e.cr_sub = subs("cp", "c2");
        assert_eq!(
            item_move(&chart, &x, &e),
            Some((a("-30"), CurAmount::zero(Currency::USD)))
        );
        // An item's account also covers its sub-accounts.
        let mut e = GlEntry::new(
            acc::OTHER_CREDITORS.code(),
            acc::BANK_FOREIGN.code(),
            a("10"),
        )
        .dr_cur(usd("1"));
        e.dr_sub = subs("cp", "c1");
        assert_eq!(
            item_move(&chart, &item(acc::OTHER_SETTLEMENTS.code(), "cp"), &e),
            Some((a("10"), usd("1")))
        );
    }

    #[test]
    fn what_is_not_in_the_balance_of_the_item_does_not_move_it() {
        let chart = chart();
        let x = item(acc::OTHER_CREDITORS.code(), "cp");
        // another counterparty
        let mut e = GlEntry::new(
            acc::OTHER_CREDITORS.code(),
            acc::BANK_FOREIGN.code(),
            a("4150"),
        )
        .dr_cur(usd("100"));
        e.dr_sub = subs("other", "c1");
        assert_eq!(item_move(&chart, &x, &e), None);
        // Another currency, or none: not in the balance by the item currency.
        let mut e = GlEntry::new(
            acc::OTHER_CREDITORS.code(),
            acc::BANK_FOREIGN.code(),
            a("4500"),
        )
        .dr_cur(CurAmount::new(a("100"), Currency::EUR));
        e.dr_sub = subs("cp", "c1");
        assert_eq!(item_move(&chart, &x, &e), None);
        let mut e = GlEntry::new(acc::OTHER_CREDITORS.code(), acc::BANK_UAH.code(), a("15"));
        e.dr_sub = subs("cp", "c1");
        assert_eq!(item_move(&chart, &x, &e), None);
        // But the side is on the item: a candidate for a later settlement.
        assert!(on_item(&chart, &x, &e.dr, &e.dr_sub));
        assert!(!on_item(&chart, &x, &e.cr, &e.cr_sub));
    }
}
