//! The «Уточнення розрахунків» calculator (`settlement_split`) keeps the split of settlements into
//! debt (361/362, 631/632) and advances (681, 371) in the ledger consistent with the `settlements`
//! register when documents of a contract are unposted, changed or back-dated.
//!
//! Every document that moves `settlements` splits its amount between the debt and the advance
//! account by the register balance *just before it*: a payment closes the debt and the rest becomes
//! an advance, a sale offsets the advance received, a refund returns the advance first, and so on.
//! When an earlier document of the same contract is unposted or reposted with another amount, or a
//! document is entered back-dated, the balance before the later documents changes and the split
//! they posted no longer matches it.
//!
//! The calculator watches `settlements` and, for every dirty key `(counterparty, contract, side)`,
//! replays the documents of the key in moment order, starting from the moment of the change. Take a
//! document with a register movement `m`, with the ledger holding `debt` on the debt account and
//! `advance` on the advance account before it. [`super::debt_change`] gives the correct change of
//! the debt: a growth of the debt first takes the advance on the advance account
//! (`m − min(advance⁺, m)`), and a settlement first closes the debt on the debt account
//! (`−min(debt⁺, |m|)`); the advance changes by the rest. An overpayment entered with the opening
//! balances on credit 361 (debit 631) is settled by that account itself and never offset through
//! 681 (371). The same goes for the overpayment that a decrease of the price of a paid sale leaves
//! when it is not credited as an advance (its movement carries [`super::KEEP_ON_DEBT`], so the
//! document settles the debt account by its whole amount). For a ledger split as the register says,
//! this is `max(b1, 0) − max(b0, 0)` (`b1 = b0 + m`). When the document's own entries make a
//! different change, they are **rebuilt as a repost would build them**: the document's own posting
//! is run again against the current register and its own entries are replaced. The ledger then does
//! not depend on the order in which documents were entered. A payment that closes a debt booked
//! back-dated is Дт 311 Кт 361 «Оплата від покупця» with the cash flow item of the payment (Ф3 line
//! 3000), not Дт 311 Кт 681 «Аванс від покупця» (line 3015) plus a reclassification, and a no-op
//! repost of the document changes nothing (Інструкція до Плану рахунків, наказ № 291: 361 —
//! заборгованість покупців, 681 — аванси одержані; НП(С)БО 4 «Звіт про рух грошових коштів»:
//! надходження від реалізації й аванси — окремі статті (unverified)).
//!
//! Only the document's own entries on the settlement accounts of the key are replaced (with the
//! money account or revenue on their other side), along with its VAT entries of the advance and of
//! the liabilities with the kopecks of their rounding (`crate::accounting::vat::liability`: the VAT
//! of an advance follows the advance). Its other entries (cost, other contracts) stay as they are.
//! Its movements that follow the balance before it (`settlements`, that is, the VAT inside the
//! balance it settles, `vatAmount`; the first event in `vat_events`; `money_nature`) are replaced
//! with those of the new posting where they differ. A document that settles the balance before it
//! is posted again even when its split stays: its VAT depends on the VAT of that balance, which an
//! earlier document may change. The entries are rebuilt only when the new posting moves the
//! register of the key by the same amount, keeps the sides of other contracts in the replaced
//! entries and gives exactly the correct split. Otherwise (a document whose posting fails now, a
//! foreign-currency sale whose hryvnia value depends on the advance, «Взаємозалік», which always
//! posts Дт 631 Кт 361), the difference `x` from the change the document actually made in the
//! ledger is booked on behalf of the document (source `settlement_split`, line of its register
//! movement):
//!
//! * customers: `x > 0` posts Дт 361 Кт 681 (an overpayment that the ledger shows as a credit of
//!   361 becomes an advance), `x < 0` posts Дт 681 Кт 361 (an advance offset against the debt);
//! * suppliers: `x > 0` posts Дт 371 Кт 631, `x < 0` posts Дт 631 Кт 371.
//!
//! The comparison is made in the contract currency (the currency amount of 362/632 for
//! foreign-currency contracts). For those contracts, the hryvnia value of the reclassified part is
//! the proportional share of the side that is being closed: the advance keeps its historical rate,
//! and a credit balance of 362 (debit of 632) its ledger value. When that side cannot cover it, the
//! document's own rate (register amount / currency amount) is used.
//!
//! Documents are left as they are when their own entries on the settlement accounts of the contract
//! do not add up to their register movement. Examples are entries entered without the register and,
//! on a foreign-currency contract, a currency amount on 362/632 other than the one in the register
//! when the document books no advance itself (the defect that
//! `engine.settlements_currency_matches_ledger` reports). The documents «Введення залишків» and
//! «Ручна операція» are also taken as given. The monthly check of settlements of the cash module
//! (closing step `cash.control`) reports such discrepancies.
//!
//! This is a core calculator: it runs in every application, first in each round. Other calculators
//! write entries on the settlement accounts of a document (the cost of a return to a supplier, its
//! price difference), and these re-trigger it for the keys of that document
//! ([`Calculator::watches_entries`]), so the split follows them in the next round.

use crate::MovementSource;
use std::collections::{BTreeSet, HashMap};

use kernel::{Amount, CurAmount, Currency, Id, Moment, MomentBound};

use super::Side;
use super::accounts::SideAccounts;
use super::queries::{ContractSubs, Position, SettlementKey};
use super::register::SettlementRecord;
use crate::accounting::fx;
use crate::accounting::rule_start::RULE_START;
use crate::error::Result;
use crate::gl::{GlEntry, StoredGlEntry};
use crate::platform::document::posting::memo::CallMemo;
use crate::platform::document::posting::{PostingCtx, ReadOnlyPhase};
use crate::platform::ledger::calc::{Calculator, DimKey, Span, Writes};
use crate::platform::ledger::derived::DerivedTx;
use crate::registers::{MovementQuery, Recorder, RegMovement, StoredMovement};

/// The register of the key and the identifiers of its dimensions and resources.
const REG: &str = SettlementRecord::CODE;
const F: super::register::SettlementRecordFields = SettlementRecord::F;

/// Source of the calculator's entries.
pub const CODE: &str = "settlement_split";

/// Document types whose split is taken as entered: the opening balances and «Ручна операція», whose
/// entries are exactly what the accountant typed in the accounting certificate (Закон № 996-XIV
/// ст. 9 ч. 1, 7, 8: the primary document is the basis of the record, and its authors answer for
/// it; as in BAS, an algorithm never changes a manual operation). Their register movements still
/// count in the balance that later documents are split by. The monthly check of settlements of the
/// cash module reports a debt and an advance that they leave under one contract (the calculator
/// must not cancel a manual offset Дт 681 Кт 361).
const AS_ENTERED: &[&str] = &["opening_balance", "manual_operation"];

/// The registers whose movements of a document follow the balance of its key just before it and are
/// rebuilt with its entries ([`Rebuild::apply`]): the settlements themselves (the VAT inside what
/// the document settles, `vatAmount`; the exchange difference of a currency debt belongs to
/// `fx_settlement`), the first event of a payment (`vat_events`, п. 187.1, 198.2 ПКУ: the rates of
/// the goods paid for) and the VAT of the money (`money_nature`).
const REBUILT_REGISTERS: &[&str] = &[
    REG,
    crate::accounting::vat::event::VAT_EVENTS,
    crate::accounting::cash::nature::NatureRecord::CODE,
];

/// See the module documentation.
pub struct SettlementSplit;

/// Account groups whose entries, when another calculator writes them, re-trigger this calculator
/// for the keys of the recorder (36 customers, 37 advances issued, 63 suppliers, 68 advances
/// received: every account the policy may name for settlements lies under them).
const WATCHED_ENTRY_ACCOUNTS: &[&str] = &[
    crate::acc::CUSTOMERS.code(),
    crate::acc::OTHER_DEBTORS_GROUP.code(),
    crate::acc::SUPPLIERS_GROUP.code(),
    crate::acc::OTHER_SETTLEMENTS.code(),
];

/// One document's register movement on a key.
#[derive(Debug, Clone)]
struct Step {
    recorder: Id,
    moment: Moment,
    line: i64,
    uah: Amount,
    /// In the currency of the contract of the key.
    cur: CurAmount,
    /// The document leaves the part of its settlement above the debt on the debt account
    /// ([`super::KEEP_ON_DEBT`]).
    keep_on_debt: bool,
}

/// Hryvnia value of a reclassification of `x` (contract currency) for a foreign-currency
/// contract; `after` is the ledger position right after the document, `b1_cur` the register
/// balance in currency after it.
fn foreign_value(x: Amount, after: Position, b1_cur: CurAmount, step: &Step) -> Amount {
    // All of them are in one currency, that of the key's contract.
    let (debt_cur, b1_cur, step_cur) =
        (after.debt_cur.amount(), b1_cur.amount(), step.cur.amount());
    let share = |part: Amount, cur: Amount, uah: Amount| -> Option<Amount> {
        if !cur.is_positive() || !uah.is_positive() || part > cur {
            return None;
        }
        if part == cur {
            return Some(uah);
        }
        Some(uah.mul_dec(part.decimal() / cur.decimal()))
    };
    let part = x.abs();
    let drained = if x.is_negative() {
        // The advance is offset: its currency amount is implied by debt − balance.
        share(part, debt_cur - b1_cur, after.advance_uah)
    } else {
        // A wrong-sided balance of the debt account becomes an advance.
        share(part, -debt_cur, -after.debt_uah)
    };
    drained.unwrap_or_else(|| {
        if step_cur.is_zero() {
            Amount::ZERO
        } else {
            part.mul_dec((step.uah.decimal() / step_cur.decimal()).abs())
        }
    })
}

/// What a document's own posting would change for one key.
struct Rebuild<'k> {
    accounts: &'k SideAccounts,
    /// Settlement accounts of both sides (customers and suppliers).
    settlement_accounts: &'k BTreeSet<String>,
    side: Side,
    contract: &'k ContractSubs,
    /// The contract currency.
    currency: Currency,
}

/// The movements of the registers rebuilt with the document ([`REBUILT_REGISTERS`]) that its new
/// posting changes.
struct ChangedMovements {
    /// Written from the new posting.
    new: Vec<RegMovement>,
    /// The stored lines they replace, and those the new posting has not. A line belongs to one
    /// register (the rows of a table keep their numbers across registers).
    stale: BTreeSet<(String, i64)>,
}

/// The entries of the document on the settlement accounts of the key, with the VAT of its advance.
struct KeyEntries {
    /// As stored.
    old: Vec<StoredGlEntry>,
    /// As the new posting gives them.
    new: Vec<(MovementSource, GlEntry)>,
    /// The document's other entries (cost, VAT, other contracts): they stay as they are.
    keep: Vec<StoredGlEntry>,
    /// The entries of other writers on the document (cost of a return written by
    /// `inventory.costing`, the price difference of a return): they stay and count in its split.
    derived: Vec<StoredGlEntry>,
}

impl KeyEntries {
    /// Whether the new posting gives exactly the entries the document already has.
    fn unchanged(&self) -> bool {
        let text = |source: &str, e: &GlEntry| {
            let mut e = e.clone();
            (e.line_no, e.moment, e.source) = (0, None, None);
            // The hints of the write are not stored, so a stored entry has none.
            e.hints = Default::default();
            format!("{source}|{e:?}")
        };
        let mut was: Vec<String> = self.old.iter().map(|s| text(&s.source, &s.entry)).collect();
        let mut now: Vec<String> = self.new.iter().map(|(s, e)| text(s, e)).collect();
        was.sort();
        now.sort();
        was == now
    }
}

impl Rebuild<'_> {
    /// Runs the document's own posting again (as `doc.post` would, against the current register).
    /// When that posting moves the register of the key by the same amount and gives the correct
    /// split `expected` (contract currency), replaces the document's own entries on the settlement
    /// accounts of the key with the new ones. `false` means the entries are left as they are.
    ///
    /// The rows that other calculators wrote on the document for the key (the exchange difference
    /// of the settled part of a currency debt, `fx_settlement`: a hryvnia-only movement and its
    /// entry) stay and count on both sides, in the register movement of the document and in the
    /// change of its ledger. The difference itself follows the new split in the same round
    /// (`fx_settlement` runs after this calculator). The document's movements that follow the
    /// balance before it ([`REBUILT_REGISTERS`]: the VAT inside what it settles, `vatAmount`, its
    /// first event, the VAT of its money) are replaced together with its entries where the new
    /// posting gives different ones, as a repost would replace them.
    fn apply(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        reads: &Rereads<'_>,
        step: &Step,
        expected: Amount,
    ) -> Result<bool> {
        let Some(doc) = tx.document_opt(&step.recorder)? else {
            return Ok(false);
        };
        if doc.moment() != step.moment {
            return Ok(false);
        }
        // A document of a module the application has not cannot be posted again.
        let Ok(ty) = tx.app().document_type(&doc.doc_type) else {
            return Ok(false);
        };
        // If a posting is now rejected (e.g. by a later check on the available money), the document
        // stays as it is, and the difference is booked as a correction.
        let Some(set) = crate::unless_refused(PostingCtx::new(tx.read(), &doc).build(ty))? else {
            return Ok(false);
        };
        let rec = Recorder {
            id: doc.id,
            org: doc.org,
            moment: doc.moment(),
        };

        // The register movement of the key must stay the same.
        let stored = tx.recorder_movements(&step.recorder)?;
        let (uah, cur) = self.moved_by(&set.regs);
        let (derived_uah, derived_cur) = self.moved_by_calculators(&stored)?;
        if cur + derived_cur != step.cur.amount() || uah + derived_uah != step.uah {
            return Ok(false);
        }

        let movements = changed_movements(tx, &rec, &set.regs, &stored)?;
        let calculators: BTreeSet<&str> = tx.app().calculators().iter().map(|c| c.code()).collect();
        let mut own: BTreeSet<MovementSource> = std::iter::once(MovementSource::PRIMARY).collect();
        own.extend(set.gl.iter().filter_map(|e| e.source.clone()));
        own.retain(|s| !calculators.contains(s.as_str()));
        let Some(posted) = numbered_entries(set.gl, &own) else {
            return Ok(false);
        };
        let entries = self.key_entries(tx, &step.recorder, posted, &own)?;
        if !self.splits_as(&entries, step, expected)? {
            return Ok(false);
        }

        // The posting gives exactly the entries and movements the document already has (a refund
        // whose VAT of the advance is still right, a payment whose VAT inside the settled debt is
        // too), so there is nothing to rewrite.
        let same_entries = entries.unchanged();
        if same_entries && movements.stale.is_empty() {
            return Ok(true);
        }
        let entries = (!same_entries).then_some(&entries);
        if movements.stale.is_empty() {
            reads.write_entries(|| rewrite(tx, &rec, &own, entries, &movements))?;
        } else {
            reads.write(|| rewrite(tx, &rec, &own, entries, &movements))?;
        }
        Ok(true)
    }

    /// What a posting moves the key by (hryvnias, contract currency).
    fn moved_by(&self, movements: &[RegMovement]) -> (Amount, Amount) {
        let (mut uah, mut cur) = (Amount::ZERO, Amount::ZERO);
        for m in movements.iter().filter(|m| self.is_key_movement(m)) {
            for (name, value) in &m.values {
                let crate::registers::ResValue::Amount(v) = value else {
                    continue;
                };
                let v = if m.sign > 0 { *v } else { -*v };
                match name.as_str() {
                    n if n == F.amount.name() => uah += v,
                    n if n == F.cur_amount.name() => cur += v,
                    _ => {}
                }
            }
        }
        (uah, cur)
    }

    /// What the movements that other calculators wrote on the document move the key by (the step
    /// counts them).
    fn moved_by_calculators(&self, stored: &[StoredMovement]) -> Result<(Amount, Amount)> {
        let (mut uah, mut cur) = (Amount::ZERO, Amount::ZERO);
        if !self.currency.is_foreign() {
            return Ok((uah, cur));
        }
        for m in stored {
            if m.register == REG && m.source != "primary" && self.is_key(|name| m.row.dim(name)) {
                let (a, c) = (
                    m.row.amount(F.amount.name())?,
                    m.row.amount(F.cur_amount.name())?,
                );
                let (a, c) = if m.sign > 0 { (a, c) } else { (-a, -c) };
                uah += a;
                cur += c;
            }
        }
        Ok((uah, cur))
    }

    /// The entries of the document split into those of the key and the rest. The VAT of the advance
    /// follows the advance: the VAT entries of the document (Кт 643 / Кт 641 of a shipment, Дт 643
    /// Кт 641 of an advance received) are rebuilt together with its entries on the settlement
    /// accounts.
    fn key_entries(
        &self,
        tx: &DerivedTx<'_, '_>,
        recorder: &Id,
        posted: Vec<(MovementSource, GlEntry)>,
        own: &BTreeSet<MovementSource>,
    ) -> Result<KeyEntries> {
        let touches = |e: &GlEntry| {
            self.accounts.touches(e, self.contract)
                || crate::accounting::vat::liability::is_liability_entry(e)
        };
        let (stored, derived): (Vec<StoredGlEntry>, Vec<StoredGlEntry>) = tx
            .recorder_entries(recorder)?
            .into_iter()
            .filter(|e| e.source != CODE)
            .partition(|e| own.contains(&e.source));
        let (old, keep) = stored.into_iter().partition(|e| touches(&e.entry));
        Ok(KeyEntries {
            old,
            new: posted.into_iter().filter(|(_, e)| touches(e)).collect(),
            keep,
            derived,
        })
    }

    /// Whether the new entries of the key can replace the stored ones: they keep the sides of other
    /// contracts, reflect the register movement of the step and split it as `expected`.
    fn splits_as(&self, entries: &KeyEntries, step: &Step, expected: Amount) -> Result<bool> {
        // An entry between this contract and another one must keep its side of the other contract.
        let mut old_other = self.other_keys(entries.old.iter().map(|e| &e.entry));
        let mut new_other = self.other_keys(entries.new.iter().map(|(_, e)| e));
        old_other.sort();
        new_other.sort();
        if old_other != new_other {
            return Ok(false);
        }
        let delta = Position::of_gl(
            entries
                .new
                .iter()
                .map(|(_, e)| e)
                .chain(entries.derived.iter().map(|e| &e.entry)),
            self.accounts,
            self.side,
            self.contract,
            self.currency,
        )?;
        let actual = if self.currency.is_foreign() {
            delta.debt_cur.amount()
        } else {
            delta.debt_uah
        };
        Ok(delta.debt_uah - delta.advance_uah == step.uah && actual == expected)
    }

    /// Sides of `entries` on the settlement accounts of other contracts (or of the other side
    /// of settlements), as comparable strings.
    fn other_keys<'e>(&self, entries: impl IntoIterator<Item = &'e GlEntry>) -> Vec<String> {
        let mut out = Vec::new();
        for e in entries {
            for (dr, account, subs, cur) in [
                (true, &e.dr, &e.dr_sub, e.dr_cur),
                (false, &e.cr, &e.cr_sub, e.cr_cur),
            ] {
                if self.settlement_accounts.contains(account.as_str())
                    && !self.accounts.is_key(account, subs, self.contract)
                {
                    out.push(format!("{dr}|{account}|{subs:?}|{}|{cur:?}", e.amount));
                }
            }
        }
        out
    }

    fn is_key_movement(&self, m: &RegMovement) -> bool {
        m.register == REG
            && self.is_key(|name| {
                m.dims
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, v)| v.as_str())
            })
    }

    /// Whether the dimensions of a movement of `settlements` are those of the key.
    fn is_key<'m>(&self, dim: impl Fn(&str) -> Option<&'m str>) -> bool {
        let [counterparty, contract] = self.contract.values();
        dim(F.counterparty.name()) == Some(counterparty)
            && dim(F.contract.name()) == Some(contract)
            && dim(F.side.name()) == Some(self.side.code())
    }
}

/// The movements that follow the balance before the document, compared line by line with the new
/// posting: the VAT inside what the document settles (`vatAmount`, a share of the VAT in the balance
/// just before it, which an earlier change has moved) with the VAT of its first event
/// (`firstEventVat`, the `vat_events` it records and the VAT of `money_nature`).
fn changed_movements(
    tx: &DerivedTx<'_, '_>,
    rec: &Recorder,
    posted: &[RegMovement],
    stored: &[StoredMovement],
) -> Result<ChangedMovements> {
    // Number the movements of the posting as `write_movements` does: a movement without its own
    // line takes the next number among those without one.
    let mut posted_lines = BTreeSet::new();
    let mut new = Vec::new();
    let mut unnumbered = 0;
    for m in posted {
        let mut m = m.clone();
        if m.line_no == 0 {
            unnumbered += 1;
            m.line_no = unnumbered;
        }
        if !REBUILT_REGISTERS.contains(&m.register.as_str()) {
            continue;
        }
        posted_lines.insert((m.register.clone(), m.line_no));
        if !tx
            .read()
            .movement_line_unchanged(rec, &MovementSource::PRIMARY, &m)?
        {
            new.push(m);
        }
    }
    let stale = stored
        .iter()
        .filter(|m| m.source == "primary" && REBUILT_REGISTERS.contains(&m.register.as_str()))
        .map(|m| (m.register.clone(), m.line_no))
        .filter(|line| !posted_lines.contains(line))
        .chain(new.iter().map(|m| (m.register.clone(), m.line_no)))
        .collect();
    Ok(ChangedMovements { new, stale })
}

/// The entries of a posting with their sources and the line numbers `write_movements` assigns them.
/// `None` if one of them belongs to a calculator, not to a source of the document (`own`).
fn numbered_entries(
    posted: Vec<GlEntry>,
    own: &BTreeSet<MovementSource>,
) -> Option<Vec<(MovementSource, GlEntry)>> {
    let mut out = Vec::new();
    let mut line = 0;
    for mut e in posted {
        if e.line_no == 0 {
            line += 1;
            e.line_no = line;
        }
        // saturate: an entry without its own source belongs to the writer, which is a document's
        // posting (`GlEntry::source`)
        let source = e.source.take().unwrap_or(MovementSource::PRIMARY);
        if !own.contains(&source) {
            return None;
        }
        out.push((source, e));
    }
    Some(out)
}

/// Rewrites the document's own sources as a repost would build them (`Writes::reposts`: the scope of
/// the calculator judges them at run time, not the type of `DerivedTx`): its entries, if `entries`
/// are given, and its changed movements.
fn rewrite(
    tx: &mut DerivedTx<'_, '_>,
    rec: &Recorder,
    own: &BTreeSet<MovementSource>,
    entries: Option<&KeyEntries>,
    movements: &ChangedMovements,
) -> Result<()> {
    let chart = tx.chart()?;
    let mut tx = tx.reposts();
    // Write the rows of the posting as a repost does: under the module of the document type, or,
    // for a movement that an extension contributed, under the module of the extension
    // (`ledger::writer::author`, `WriteCtx::insert_movement`).
    let author = tx.author(&rec.id, "primary")?;
    if let Some(entries) = entries {
        for source in own {
            tx.delete_gl_entries(&rec.id, Some(source), None)?;
        }
        for stored in &entries.keep {
            let mut e = stored.entry.clone();
            e.line_no = stored.line_no;
            e.moment = Some(stored.moment);
            tx.insert_gl_entry(rec, &stored.source, &e, &chart, author)?;
        }
        for (source, e) in &entries.new {
            tx.insert_gl_entry(rec, source, e, &chart, author)?;
        }
    }
    for (register, line) in &movements.stale {
        tx.delete_register_line(&rec.id, &MovementSource::PRIMARY, *line, register)?;
    }
    for m in &movements.new {
        tx.insert_movement(rec, &MovementSource::PRIMARY, m, author)?;
    }
    Ok(())
}

/// The re-run postings for the documents of one key.
///
/// They form one read phase: their read-only windows share one switch of `query_only` (each switch
/// expires every prepared statement), lifted only before a write. Most of them give exactly the
/// rows the document already has, and each reads the events of the contract before it, so the scope
/// of the replay remembers them until a movement changes: otherwise the replay of a contract of n
/// documents reads n²/2 events several times over.
struct Rereads<'c> {
    conn: &'c rusqlite::Connection,
    phase: ReadOnlyPhase<'c>,
    memo: CallMemo,
}

impl<'c> Rereads<'c> {
    fn begin(conn: &'c rusqlite::Connection) -> Self {
        Rereads {
            conn,
            phase: ReadOnlyPhase::begin(conn),
            memo: CallMemo::replay(conn),
        }
    }

    /// Writes rows of a document.
    fn write<R>(&self, f: impl FnOnce() -> Result<R>) -> Result<R> {
        self.phase.lower()?;
        f()
    }

    /// [`Rereads::write`] of entries only, which no remembered read depends on.
    fn write_entries<R>(&self, f: impl FnOnce() -> Result<R>) -> Result<R> {
        self.write(|| self.memo.over_entries(self.conn, f))
    }
}

/// The keys of the settlements of the dirty keys `keys`, in their order, each once.
///
/// A dirty key names the invoice for payment too, while a replay takes the contract with all its
/// invoices. So the spans of the invoices of one contract are one replay, over all of them:
/// otherwise a contract of n documents under m invoices is replayed m times.
fn contracts(keys: &[(DimKey, Span)]) -> Result<Vec<(SettlementKey, Span)>> {
    let mut out: Vec<(SettlementKey, Span)> = Vec::new();
    let mut at: HashMap<SettlementKey, usize> = HashMap::new();
    for (key, span) in keys {
        let Some(key) = SettlementKey::of(key)? else {
            continue;
        };
        match at.get(&key) {
            Some(&i) => {
                let whole = &mut out[i].1;
                whole.from = whole.from.min(span.from);
                // `None`: to the end of the history.
                whole.through = whole.through.zip(span.through).map(|(a, b)| a.max(b));
            }
            None => {
                at.insert(key, out.len());
                out.push((key, *span));
            }
        }
    }
    Ok(out)
}

/// Rebuilds the corrections of one key from `span.from` (inclusive).
pub fn rebuild_key(
    tx: &mut DerivedTx<'_, '_>,
    org: &Id,
    key: SettlementKey,
    span: Span,
) -> Result<()> {
    // Replay the documents of the key from the change on, or only up to the reposted documents when
    // the engine cuts their propagation off (`platform::ledger::cutoff`): every later step reads
    // the books before it, which those documents leave as they were unless their rows change.
    let mut query = MovementQuery::new(super::REGISTER, *org)
        .filter(key.filter())
        .after(MomentBound::Before(span.from));
    if let Some(through) = span.through {
        query = query.through(MomentBound::Through(through));
    }
    let movements = tx.movements(&query)?;
    let currency = fx::contract_currency_strict(tx, key.contract)?;
    let steps = steps_of(&movements, currency)?;
    let Some(first) = steps.first() else {
        return Ok(());
    };
    for s in &steps {
        tx.delete_gl_entries(&s.recorder, Some(s.line))?;
    }

    let mut replay = Replay::open(tx, org, key, currency, first.moment)?;
    // Whether the key keeps any balance by an invoice for payment (then the documents of an invoice
    // settle the balance of their invoice).
    let any_invoice = movements.iter().any(|m| {
        m.row
            .dim(super::invoice::dim())
            .is_some_and(|v| !v.is_empty())
    });
    replay.keyed = replay.keyed.filter(|k| any_invoice || !k.is_plain());
    let reads = Rereads::begin(tx.conn());
    for s in &steps {
        replay.step(tx, &reads, s, span.from)?;
    }
    Ok(())
}

/// The movements of a key joined by document, in their order.
fn steps_of(movements: &[StoredMovement], currency: Currency) -> Result<Vec<Step>> {
    let mut steps: Vec<Step> = Vec::new();
    for m in movements {
        let (uah, cur) = (
            m.row.amount(F.amount.name())?,
            CurAmount::new(m.row.amount(F.cur_amount.name())?, currency),
        );
        let (uah, cur) = if m.sign > 0 { (uah, cur) } else { (-uah, -cur) };
        let keep = super::keeps_on_debt(m)?;
        match steps.last_mut() {
            Some(last) if last.recorder == m.recorder_id && last.moment == m.moment => {
                last.uah += uah;
                last.cur = last.cur.checked_add(cur)?;
                last.line = last.line.min(m.line_no);
                last.keep_on_debt |= keep;
            }
            _ => steps.push(Step {
                recorder: m.recorder_id,
                moment: m.moment,
                line: m.line_no,
                uah,
                cur,
                keep_on_debt: keep,
            }),
        }
    }
    Ok(steps)
}

/// The replay of one key: the accounts it is split on and its balances just before the next step.
struct Replay<'a> {
    org: &'a Id,
    key: SettlementKey,
    contract: ContractSubs,
    currency: Currency,
    chart: crate::Chart,
    accounts: SideAccounts,
    /// Settlement accounts of both sides (customers and suppliers).
    settlement_accounts: BTreeSet<String>,
    /// Whether the debt account keeps the currency of the contract.
    debt_is_currency: bool,
    /// The register balance in hryvnias and in the currency of the contract.
    register: (Amount, Amount),
    /// The split follows where the balance lies in the ledger, not only the register: the position
    /// of the key, moved by every step.
    ledger: Position,
    /// The balances by invoice for payment: a document of an invoice settles the balance
    /// of its invoice (`super::invoice`), the others the balance of the contract.
    keyed: Option<super::invoice::KeyedBalances>,
    /// The step just made: its movements, as they stand now, are not in `keyed` yet.
    previous: Option<Id>,
}

impl<'a> Replay<'a> {
    /// The key just before its first step.
    fn open(
        tx: &DerivedTx<'_, '_>,
        org: &'a Id,
        key: SettlementKey,
        currency: Currency,
        first: Moment,
    ) -> Result<Self> {
        let side = key.side;
        // The debt account by the party (362 / 632 for a nonresident), the comparison in the
        // currency by the contract.
        let party = super::accounts::foreign_accounts(tx, &key.counterparty.id())?;
        let accounts = SideAccounts::resolve(tx, org, first.date, side, party)?;
        let chart = tx.chart()?;
        let debt_is_currency = chart.get(&accounts.debt).is_some_and(|a| a.currency);
        let other_side = SideAccounts::resolve(tx, org, first.date, side.opposite(), party)?;
        let settlement_accounts = [&accounts, &other_side]
            .into_iter()
            .flat_map(|a| a.debt_accounts.iter().chain(&a.advance_accounts).cloned())
            .collect();
        let before = MomentBound::Before(first);
        let keyed = super::invoice::KeyedBalances::read(&tx.read(), org, key, before, None)?;
        // The balance of the contract is the sum of its balances by invoice: one read for both.
        let start = keyed.register();
        Ok(Replay {
            org,
            key,
            contract: key.subs(),
            currency,
            chart,
            debt_is_currency,
            register: (start.amount, start.cur.amount()),
            ledger: Position::at(tx, org, &accounts, key, before)?,
            accounts,
            settlement_accounts,
            keyed: Some(keyed),
            previous: None,
        })
    }

    /// Brings the entries of one document to the split of its movement `s`; `from` is the moment of
    /// the change.
    fn step(
        &mut self,
        tx: &mut DerivedTx<'_, '_>,
        reads: &Rereads<'_>,
        s: &Step,
        from: Moment,
    ) -> Result<()> {
        let invoice = self.next_invoice(tx, s)?;
        let before = self.register;
        self.register = (before.0 + s.uah, before.1 + s.cur.amount());
        let entries = tx.recorder_entries(&s.recorder)?;
        let delta = Position::of_entries(
            &entries,
            CODE,
            &self.accounts,
            self.key.side,
            &self.contract,
            self.currency,
        )?;
        if self.stays_as_posted(tx, s, delta)? {
            return self.ledger.shift(delta);
        }

        let foreign = self.currency.is_foreign();
        let expected = self.debt_change(s, invoice, before);
        let actual = if foreign {
            delta.debt_cur.amount()
        } else {
            delta.debt_uah
        };
        // The document ends up with the debt change `expected` (rebuilt or corrected below).
        self.ledger.shift(if foreign {
            Position {
                debt_cur: CurAmount::new(expected, self.currency),
                ..delta
            }
        } else {
            Position {
                debt_uah: expected,
                advance_uah: expected - s.uah,
                ..delta
            }
        })?;

        let wrong_by = expected - actual;
        if wrong_by.is_zero() && !self.vat_follows(s, from, before, &entries) {
            return Ok(());
        }
        let rebuild = Rebuild {
            accounts: &self.accounts,
            settlement_accounts: &self.settlement_accounts,
            side: self.key.side,
            contract: &self.contract,
            currency: self.currency,
        };
        if rebuild.apply(tx, reads, s, expected)? || wrong_by.is_zero() {
            return Ok(());
        }
        self.correct(tx, reads, s, wrong_by)
    }

    /// The deal the document of the step settles and, for a return, the deal it credits its money to
    /// (`super::invoice::credited_to`). The previous step, as it stands
    /// now (rebuilt or corrected), first moves the balances by invoice.
    fn next_invoice(
        &mut self,
        tx: &DerivedTx<'_, '_>,
        s: &Step,
    ) -> Result<(super::invoice::DealKey, Option<super::invoice::DealKey>)> {
        let previous = self.previous.replace(s.recorder);
        // No balance of the deal names an invoice: every document settles the contract as a whole.
        let Some(keyed) = &mut self.keyed else {
            return Ok((super::invoice::DealKey::Contract, None));
        };
        if let Some(previous) = previous {
            keyed.absorb(&tx.recorder_movements(&previous)?, self.key)?;
        }
        match tx.document_opt(&s.recorder)? {
            Some(doc) => {
                let (side, counterparty) = (self.key.side, self.key.counterparty);
                Ok((
                    super::invoice::settled_key(&tx.read(), &doc, self.key, keyed)?,
                    super::invoice::credited_to(&tx.read(), &doc, side, counterparty)?,
                ))
            }
            None => Ok((super::invoice::DealKey::Contract, None)),
        }
    }

    /// Whether the entries of the document are left as posted: it is taken as entered
    /// ([`AS_ENTERED`]), or its posting is defective.
    ///
    /// The document's own entries must reflect its register movement in hryvnias and, on a
    /// foreign-currency contract without an advance of its own, also in the currency of the
    /// contract (the advance accounts carry no currency amount). A document that books a currency
    /// amount other than the one it moves in the register has a defective posting: it is left as it
    /// is for `engine.settlements_currency_matches_ledger` to report, not hidden behind a
    /// reclassification to the advance account.
    fn stays_as_posted(&self, tx: &DerivedTx<'_, '_>, s: &Step, delta: Position) -> Result<bool> {
        let kind = tx.document_type_of(&s.recorder)?;
        if kind.as_deref().is_some_and(|k| AS_ENTERED.contains(&k)) {
            return Ok(true);
        }
        let other_currency_amount = self.currency.is_foreign()
            && self.debt_is_currency
            && delta.advance_uah.is_zero()
            && delta.debt_cur != s.cur;
        Ok(delta.debt_uah - delta.advance_uah != s.uah || other_currency_amount)
    }

    /// What the step must change the debt by, in the currency of the comparison; `before` is the
    /// register balance before it.
    ///
    /// The one rule of the documents (`super::debt_change`): a growth of the debt first takes the
    /// advance on the advance account, a settlement first closes the debt on the debt account, and
    /// an overpayment entered on the debt account is settled by that account. A settlement marked
    /// to keep its excess on the debt account (a decrease of the price of a paid sale, not credited
    /// as an advance) settles the debt account by its whole amount: the overpayment is the seller's
    /// debt on the credit of 361.
    fn debt_change(
        &self,
        s: &Step,
        (invoice, credit): (super::invoice::DealKey, Option<super::invoice::DealKey>),
        before: (Amount, Amount),
    ) -> Amount {
        let foreign = self.currency.is_foreign();
        let moved = if foreign { s.cur.amount() } else { s.uah };
        if s.keep_on_debt && moved.is_negative() {
            return moved;
        }
        let view = self
            .keyed
            .as_ref()
            .and_then(|k| k.view_crediting(invoice, credit));
        // What the accounts of the contract hold: in a currency, the advance implied by the register.
        let held = super::LedgerParts {
            debt_uah: self.ledger.debt_uah,
            debt_cur: self.ledger.debt_cur,
            advance_uah: self.ledger.advance_uah,
            advance_cur: CurAmount::new(
                if foreign {
                    self.ledger.debt_cur.amount() - before.1
                } else {
                    self.ledger.advance_uah
                },
                self.currency,
            ),
        };
        let deal = view.and_then(|v| v.ledger).map(|l| l.held_in(held));
        let (debt, advance) = match deal {
            // A document of an invoice takes the debt and the advance of its invoice, within what
            // the advance account of the contract holds (`queries::document_balance`).
            Some(l) if foreign => (l.debt_cur.amount(), l.advance_cur.amount()),
            Some(l) => (l.debt_uah, l.advance_uah),
            None if foreign => (held.debt_cur.amount(), held.advance_cur.amount()),
            None => (held.debt_uah, held.advance_uah),
        };
        super::debt_change(debt, advance, moved)
    }

    /// Whether a document with the right split is posted again for its VAT.
    ///
    /// A document that settles the balance before it (a payment of a debt, a sale offsetting an
    /// advance, a refund of an advance) reads the VAT inside that balance: the VAT of the debt it
    /// settles (`settlements.vatAmount`), the VAT of the advance it closes on 643, together with
    /// the rounding kopecks, and the VAT of the advance it returns. An earlier document of the key
    /// may change that VAT without changing the split of this document. Otherwise the order of
    /// entry would decide the kopecks (a refund's transition is 2,34 when entered and 2,33 when
    /// reposted; a sale closes 3,84 of an advance whose VAT is 3,83).
    fn vat_follows(
        &self,
        s: &Step,
        from: Moment,
        before: (Amount, Amount),
        entries: &[StoredGlEntry],
    ) -> bool {
        let (balance, moved) = if self.currency.is_foreign() {
            (before.1, s.cur.amount())
        } else {
            (before.0, s.uah)
        };
        let settles = (balance.is_positive() && moved.is_negative())
            || (balance.is_negative() && moved.is_positive());
        // A document at the moment of the change is the changed document itself: its posting has
        // just read the balance before it, and nothing at or after its own moment moves that
        // balance.
        (s.moment > from && settles)
            || (self.key.side == Side::Customer && self.returns_advance(entries))
    }

    /// Whether the document's own entries return an advance of the key in money (Дт 681 of the
    /// contract, with the other side outside the settlement accounts: «Повернення авансу покупцю»)
    /// or move the VAT of an advance between the kinds of 643 (Дт 643 Кт 643). Such a posting reads
    /// the contract's «ПДВ авансу» balance before it.
    fn returns_advance(&self, entries: &[StoredGlEntry]) -> bool {
        let vat = crate::accounting::vat::liability::ADVANCE_VAT;
        entries.iter().filter(|e| e.source != CODE).any(|s| {
            let e = &s.entry;
            (e.dr.starts_with(vat) && e.cr.starts_with(vat))
                || (self.accounts.advance_accounts.contains(e.dr.as_str())
                    && self.accounts.is_key(&e.dr, &e.dr_sub, &self.contract)
                    && !self.settlement_accounts.contains(e.cr.as_str())
                    && !e.cr.starts_with(vat))
        })
    }

    /// Books the correction of a document whose entries change the debt by `wrong_by` less than its
    /// movement: a reclassification between the debt and the advance accounts.
    fn correct(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        reads: &Rereads<'_>,
        s: &Step,
        wrong_by: Amount,
    ) -> Result<()> {
        let side = self.key.side;
        let foreign = self.currency.is_foreign();
        let uah = if foreign {
            let after = Position::at(
                tx,
                self.org,
                &self.accounts,
                self.key,
                MomentBound::Through(s.moment),
            )?;
            let register = CurAmount::new(self.register.1, self.currency);
            foreign_value(wrong_by, after, register, s)
        } else {
            wrong_by.abs()
        };

        let debt_grows = wrong_by.is_positive();
        // Customers: the debt grows with a debit of 361; suppliers: with a credit of 631.
        let debt_on_debit = match side {
            Side::Customer => debt_grows,
            Side::Supplier => !debt_grows,
        };
        let (dr, cr) = if debt_on_debit {
            (&self.accounts.debt, &self.accounts.advance)
        } else {
            (&self.accounts.advance, &self.accounts.debt)
        };
        let mut e = GlEntry::between(
            crate::typed::Account::stored(dr),
            crate::typed::Account::stored(cr),
            uah,
        )
        .dr_subs(self.contract.values())
        .cr_subs(self.contract.values())
        .content(correction_text(side, debt_grows))
        .line(s.line);
        if foreign && self.debt_is_currency {
            let cur = CurAmount::new(wrong_by.abs(), self.currency);
            e = super::with_cur(e, debt_on_debit, cur);
        }
        let rec = Recorder {
            id: s.recorder,
            org: *self.org,
            moment: s.moment,
        };
        reads.write_entries(|| tx.insert_gl_entry(&rec, &e, &self.chart))?;
        Ok(())
    }
}

fn correction_text(side: Side, debt_grows: bool) -> &'static str {
    match (side, debt_grows) {
        (Side::Customer, false) => {
            "Уточнення розрахунків: залік авансу покупця в погашення заборгованості"
        }
        (Side::Customer, true) => "Уточнення розрахунків: переплата покупця віднесена на аванси",
        (Side::Supplier, false) => {
            "Уточнення розрахунків: залік авансу постачальнику в погашення заборгованості"
        }
        (Side::Supplier, true) => {
            "Уточнення розрахунків: переплата постачальнику віднесена на аванси"
        }
    }
}

impl Calculator for SettlementSplit {
    fn code(&self) -> &str {
        CODE
    }

    /// What it reads besides the books (`Calculator::reads`): the classes that its runs read; every
    /// run is checked against them.
    fn reads(&self) -> crate::calc::Reads {
        crate::calc::Reads {
            info: &[
                "accounting_policy",
                "diia_city_status",
                "exchange_rate",
                // An increase of the price closes the advance by a rule with a start
                // (`advance_lots::PRICE_INCREASE_TWO_ADJUSTMENTS`).
                // An advance moved between two contracts of a buyer (`AdvanceMove`) follows the rule in
                // force on its date.
                RULE_START,
                "tax_status",
            ],
            cards: &["contract", "counterparty", "organization"],
            // It rebuilds the postings of documents of any module (`Writes::reposts`), so it reads
            // what they name (an item, a fixed asset, a store of a module, a receivable item). It
            // also reads cards that no document names (`calc_reads::unnamed`): the currency of a
            // contract and the national currency, of which it reads only the code (a column of the
            // card, not its data: the contract of the key replays it through `cards`), and the
            // classifiers found by their codes (a cash flow item, an expense or income item, a
            // receivables item, a tax, a kind of VAT balance). Their ids are subcontos and their
            // data gives the accounts of the other legs (the account of the item of a commission
            // agent's fee, of a tax), never the split of the key. So a change replays nothing, and
            // a rebuilt entry takes the card as a repost would. A card found by a value that its
            // documents name is declared by its catalog (`CatalogTypeMeta::found_by`: the store of
            // a warehouse).
            posted_cards: &[
                crate::calc::Reads::ANY_POSTED,
                "cash_flow_item",
                "currency",
                "expense_item",
                "income_item",
                "receivable_item",
                "tax",
                "vat_balance_kind",
            ],
            tables: &[],
            document_tables: &[],
        }
    }
    fn label(&self) -> Option<&str> {
        Some("Розподіл оплати (борг / аванс)")
    }

    fn watches(&self) -> &[&str] {
        &[REG]
    }

    /// A document's split counts the entries that other calculators wrote on it on the settlement
    /// accounts, such as the cost of a return valued by the costing calculator or the price
    /// difference of a return to a supplier. A change to them re-triggers this calculator for the
    /// keys of the document; otherwise a price difference re-valued in a later round of the
    /// calculators would leave the split of the return unchanged. So it needs no place after them
    /// in a round: it runs first, and the core registers it before the modules.
    fn watches_entries(&self) -> &[&'static str] {
        WATCHED_ENTRY_ACCOUNTS
    }

    /// Writes its corrections on the debt and advance accounts (361/362 ↔ 681, 631/632 ↔ 371; the
    /// policy `trade_accounts` may name others), and rebuilds the document's own entries of the
    /// key, with its movements that follow the balance before it ([`REBUILT_REGISTERS`]), as a
    /// repost would build them. The movement of the key itself belongs to the document, and the
    /// exchange difference of its settled part belongs to `fx_settlement`.
    fn writes(&self) -> Writes {
        Writes {
            registers: REBUILT_REGISTERS,
            accounts: const {
                &[
                    crate::acc::DOMESTIC_CUSTOMERS.code(),
                    crate::acc::FOREIGN_CUSTOMERS.code(),
                    crate::acc::ADVANCES_ISSUED.code(),
                    crate::acc::SUPPLIERS.code(),
                    crate::acc::FOREIGN_SUPPLIERS.code(),
                    crate::acc::ADVANCES_RECEIVED.code(),
                ]
            },
            reposts: true,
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
        let keys: Vec<(DimKey, Moment)> = keys.iter().map(|k| (k.clone(), from)).collect();
        self.recalc_keys(tx, org, &keys)
    }

    /// Keys are independent: each is replayed from its own moment.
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

    /// The documents of a key replay one by one in the order of their moments, each against the
    /// books before it: a span stops after its last moment.
    fn replays_spans(&self) -> bool {
        true
    }

    fn recalc_spans(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        keys: &[(DimKey, Span)],
    ) -> Result<()> {
        for (key, span) in contracts(keys)? {
            rebuild_key(tx, org, key, span)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn usd(s: &str) -> CurAmount {
        CurAmount::new(a(s), Currency::USD)
    }

    fn step(uah: &str, cur: &str) -> Step {
        Step {
            recorder: Id::new(),
            moment: Moment::start_of(kernel::Date::from_ymd_opt(2026, 3, 1).unwrap()),
            line: 1,
            uah: a(uah),
            cur: usd(cur),
            keep_on_debt: false,
        }
    }

    #[test]
    fn the_invoices_of_a_contract_are_one_replay_over_all_their_spans() {
        let on = |day| Moment::start_of(kernel::Date::from_ymd_opt(2026, 3, day).unwrap());
        let (buyer, one, other) = (Id::new(), Id::new(), Id::new());
        let dirty = |contract: Id, invoice: Option<Id>, from: u32, through: Option<u32>| {
            let dims = vec![
                Some(buyer.to_string()),
                Some(contract.to_string()),
                Some(Side::Customer.code().to_string()),
                invoice.map(|i| i.to_string()),
            ];
            let span = Span {
                from: on(from),
                through: through.map(on),
            };
            (
                DimKey {
                    register: REG.to_string(),
                    dims,
                },
                span,
            )
        };
        let spans = |keys: &[(DimKey, Span)]| -> Vec<(Id, Moment, Option<Moment>)> {
            contracts(keys)
                .unwrap()
                .into_iter()
                .map(|(k, s)| (k.contract.id(), s.from, s.through))
                .collect()
        };
        let keys = [
            dirty(one, None, 5, Some(5)),
            dirty(other, None, 9, None),
            dirty(one, Some(Id::new()), 3, Some(4)),
        ];
        assert_eq!(
            spans(&keys),
            [(one, on(3), Some(on(5))), (other, on(9), None)]
        );
        // A span to the end of the history makes the whole replay go there, in any order.
        for open in [0, 1] {
            let mut keys = [
                dirty(one, None, 5, Some(5)),
                dirty(one, Some(Id::new()), 7, Some(8)),
            ];
            keys[open].1.through = None;
            assert_eq!(spans(&keys), [(one, on(5), None)]);
        }
    }

    #[test]
    fn foreign_offset_keeps_advance_rate() {
        // An advance of 100 USD was received at 40.00 (4000.00 on 681). 362 shows a debt of 100 USD
        // (4100.00 at 41.00) that the register says is already covered (balance 0), so offsetting
        // 100 USD takes the advance's 4000.00, not 4100.00.
        let after = Position {
            debt_uah: a("4100"),
            debt_cur: usd("100"),
            advance_uah: a("4000"),
        };
        assert_eq!(
            foreign_value(a("-100"), after, usd("0"), &step("4100", "100")),
            a("4000.00")
        );
        // Half of it: 50 / 100 × 4000.00 = 2000.00.
        let after = Position {
            debt_uah: a("2050"),
            debt_cur: usd("50"),
            advance_uah: a("4000"),
        };
        // Balance after = −50 USD (advance 100 − debt 50) → implied advance 50 − (−50) = 100.
        assert_eq!(
            foreign_value(a("-50"), after, usd("-50"), &step("2050", "50")),
            a("2000.00")
        );
    }

    #[test]
    fn foreign_overpayment_moves_ledger_value() {
        // 362 has a credit of 100 USD worth 4150.00: it becomes an advance at that value.
        let after = Position {
            debt_uah: a("-4150"),
            debt_cur: usd("-100"),
            advance_uah: Amount::ZERO,
        };
        assert_eq!(
            foreign_value(a("100"), after, usd("-100"), &step("-4150", "-100")),
            a("4150.00")
        );
    }

    #[test]
    fn foreign_fallback_uses_document_rate() {
        // Neither side has a balance to close, so the document's own rate applies: 30 USD at 41.50
        // = 1245.00.
        let after = Position::zero(Currency::USD);
        assert_eq!(
            foreign_value(a("30"), after, usd("0"), &step("-4150", "-100")),
            a("1245.00")
        );
    }
}
