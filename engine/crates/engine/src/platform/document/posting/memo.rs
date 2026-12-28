//! The memo of one read pass of a call ([`CallMemo`]): a value computed from the data of the
//! database (`remember`) is computed once per key while the pass lasts, instead of once per use.
//!
//! **Why.** A read of one document may compute the same thing hundreds of times. Without the memo,
//! the warnings of an incoming tax invoice walk every purchase of ст. 199 ПКУ and compute the share
//! of the taxable supplies for each, that is, the return of the twelve months of the previous year
//! each time: 566 × 12 = 6 792 returns on one opening of the form of `demo_it_diia` (10 s). With
//! the memo, once per year and month.
//!
//! **Not a cache of results**. What is remembered is what the database holds in the snapshot of the
//! pass; the scope ends with the pass ([`CallMemo`] is a guard on the stack), so nothing outlives
//! the call, and the next call reads the database again. Three rules keep it so:
//!
//! * a scope is entered only around a read (the warnings of a form, the walk of the uses of the
//!   goods of п. 198.5 ПКУ, the share of ст. 199 ПКУ), never around a write;
//! * the memo belongs to the connection that entered it: a read through another connection does not
//!   see it;
//! * if anything writes on that connection inside the scope all the same (a nested call of a
//!   method, a savepoint), the memo forgets everything it holds at the next `remember`: the row
//!   counter of the connection (`total_changes`) is compared on every use, so a value read before a
//!   write is never served after it.
//!
//! The first scope of a thread owns the memo; a nested one changes nothing. Without a scope
//! `remember` simply computes.
//!
//! **The scope of a replay** ([`CallMemo::replay`]) is the one exception to the first rule: a
//! calculator that posts the documents of one contract again one after another writes between them.
//! Its reads of the contract ([`replayed`]) are of registers, documents and cards, not of the
//! entries of the ledger, so they outlive a write of entries alone ([`CallMemo::over_entries`]);
//! any other write makes the memo forget them too.

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;

use rusqlite::Connection;

use super::PostingReads;
use crate::error::Result;
use crate::platform::ledger::folds;

/// The values of one pass: by the type of the key and the value, then by the key.
struct Memo {
    /// The address of the pass's connection.
    conn: usize,
    /// `total_changes` of that connection when the values were read.
    changes: u64,
    maps: Maps,
    /// The values of [`replayed`]; `None` outside the scope of a replay.
    replay: Option<Maps>,
}

/// The values by the types of the key and of the value.
type Maps = HashMap<TypeId, Box<dyn Any>>;

impl Memo {
    fn new(conn: &Connection, replay: Option<Maps>) -> Memo {
        Memo {
            conn: std::ptr::from_ref(conn).addr(),
            changes: conn.total_changes(),
            maps: Maps::new(),
            replay,
        }
    }

    /// Something has written on the connection since the values were read, so none of them holds.
    fn written(&mut self, changes: u64) {
        self.maps.clear();
        if let Some(replay) = &mut self.replay {
            replay.clear();
        }
        self.changes = changes;
    }
}

/// The value of `key` in `maps`.
fn found<K: Hash + Eq + 'static, V: Clone + 'static>(maps: &Maps, key: &K) -> Option<V> {
    maps.get(&TypeId::of::<HashMap<K, V>>())?
        .downcast_ref::<HashMap<K, V>>()?
        .get(key)
        .cloned()
}

fn keep<K: Hash + Eq + 'static, V: Clone + 'static>(maps: &mut Maps, key: K, value: V) {
    if let Some(map) = maps
        .entry(TypeId::of::<HashMap<K, V>>())
        .or_insert_with(|| Box::new(HashMap::<K, V>::new()))
        .downcast_mut::<HashMap<K, V>>()
    {
        map.insert(key, value);
    }
}

thread_local! {
    static MEMO: RefCell<Option<Memo>> = const { RefCell::new(None) };
}

/// The memo scope of one read pass (module docs): `remember` computes a value once per key until
/// the guard is dropped.
#[must_use = "the memo lives while the guard does"]
pub struct CallMemo {
    owner: bool,
}

impl CallMemo {
    /// Enters the memo for the reads of `reads` until the guard is dropped (a nested scope changes
    /// nothing). Only around code that reads (module docs).
    pub fn enter(reads: &dyn PostingReads) -> CallMemo {
        // The connection keys the memo, it is not read: not an input of a judgement
        // (`verdict::capture::raw`).
        CallMemo::open(Memo::new(super::read_ctx(reads).capture_key(), None))
    }

    /// Enters the memo for a calculator that posts the documents of one contract again one after
    /// another (module docs).
    pub(crate) fn replay(conn: &Connection) -> CallMemo {
        CallMemo::open(Memo::new(conn, Some(Maps::new())))
    }

    fn open(memo: Memo) -> CallMemo {
        let owner = MEMO.with(|m| {
            let mut m = m.borrow_mut();
            let owner = m.is_none();
            m.get_or_insert(memo);
            owner
        });
        CallMemo { owner }
    }

    /// Runs `write`, which writes nothing but entries of the ledger (and the folds of them), in the
    /// scope of a replay on `conn`: the values of [`replayed`] stay.
    pub(crate) fn over_entries<R>(
        &self,
        conn: &Connection,
        write: impl FnOnce() -> Result<R>,
    ) -> Result<R> {
        let (addr, before) = (std::ptr::from_ref(conn).addr(), conn.total_changes());
        let written = write()?;
        // The folds of the entries are written now: later, their rows would count as another write.
        folds::flush(conn)?;
        MEMO.with(|m| {
            // Values read before an earlier write are left to the next use to forget.
            if let Some(memo) = m
                .borrow_mut()
                .as_mut()
                .filter(|memo| memo.conn == addr && memo.changes == before)
            {
                memo.maps.clear();
                memo.changes = conn.total_changes();
            }
        });
        Ok(written)
    }

    /// Runs `f` in its own scope on the connection of `reads`, with the memo of the pass put aside
    /// and restored afterwards. The computation of a remembered read (`platform::verdict::memo`)
    /// captures the classes of the input it reads itself, so it takes no value that another
    /// computation of the call read before it.
    pub(crate) fn isolated<R>(reads: &dyn PostingReads, f: impl FnOnce() -> R) -> R {
        let outer = MEMO.with(|m| m.borrow_mut().take());
        #[repr(transparent)]
        struct Back(Option<Memo>);
        impl Drop for Back {
            fn drop(&mut self) {
                let outer = self.0.take();
                MEMO.with(|m| *m.borrow_mut() = outer);
            }
        }
        let _back = Back(outer);
        let _own = CallMemo::enter(reads);
        f()
    }

    /// Whether a scope of the memo is open on the connection of `reads` (tests).
    pub fn is_open(reads: &dyn PostingReads) -> bool {
        let key = std::ptr::from_ref(super::read_ctx(reads).capture_key()).addr();
        MEMO.with(|m| m.borrow().as_ref().is_some_and(|memo| memo.conn == key))
    }
}

impl Drop for CallMemo {
    fn drop(&mut self) {
        if self.owner {
            MEMO.with(|m| *m.borrow_mut() = None);
        }
    }
}

/// The value of `key`, computed by `compute` once per scope of the memo ([`CallMemo`]) on the
/// connection of `reads`, or every time without a scope. The type of the key names what is computed
/// (one key type per kind of value), and the value is returned as a clone. An error is not
/// remembered.
pub fn remember<K, V>(
    reads: &dyn PostingReads,
    key: K,
    compute: impl FnOnce() -> Result<V>,
) -> Result<V>
where
    K: Hash + Eq + 'static,
    V: Clone + 'static,
{
    let conn = super::read_ctx(reads).capture_key();
    match once(conn, |memo| Some(&mut memo.maps), key, compute)? {
        Once::Value(value) => Ok(value),
        Once::NoScope(compute) => compute(),
    }
}

/// The value of `key`, computed by `compute` once per scope of a replay ([`CallMemo::replay`]) on
/// the connection of `reads`; `None` outside such a scope. The computation reads no entries of the
/// ledger ([`CallMemo::over_entries`]).
pub(crate) fn replayed<K, V>(
    reads: &dyn super::BoundedReads,
    key: K,
    compute: impl FnOnce() -> Result<V>,
) -> Result<Option<V>>
where
    K: Hash + Eq + 'static,
    V: Clone + 'static,
{
    let conn = super::bounded_read_ctx(reads).capture_key();
    Ok(
        match once(conn, |memo| memo.replay.as_mut(), key, compute)? {
            Once::Value(value) => Some(value),
            Once::NoScope(_) => None,
        },
    )
}

/// What [`once`] found.
enum Once<V, F> {
    Value(V),
    /// No such scope is open on the connection: the computation comes back unused.
    NoScope(F),
}

/// The value of `key` among those that `of` names in the memo open on `conn`, computed by `compute`
/// if they have none.
fn once<K, V, F>(
    conn: &Connection,
    of: impl Fn(&mut Memo) -> Option<&mut Maps>,
    key: K,
    compute: F,
) -> Result<Once<V, F>>
where
    K: Hash + Eq + 'static,
    V: Clone + 'static,
    F: FnOnce() -> Result<V>,
{
    let addr = std::ptr::from_ref(conn).addr();
    let changes = conn.total_changes();
    let known = MEMO.with(|m| {
        let mut m = m.borrow_mut();
        let memo = m.as_mut().filter(|memo| memo.conn == addr)?;
        if memo.changes != changes {
            memo.written(changes);
        }
        Some(found(of(memo)?, &key))
    });
    match known {
        None => Ok(Once::NoScope(compute)),
        Some(Some(value)) => Ok(Once::Value(value)),
        Some(None) => {
            // Computed outside the borrow, since the computation may remember values itself.
            let value = compute()?;
            let changes = conn.total_changes();
            MEMO.with(|m| {
                let mut m = m.borrow_mut();
                if let Some(memo) = m.as_mut().filter(|memo| memo.conn == addr) {
                    // The computation itself wrote, so what it read no longer belongs to the
                    // snapshot.
                    if memo.changes != changes {
                        memo.written(changes);
                    } else if let Some(maps) = of(memo) {
                        keep(maps, key, value.clone());
                    }
                }
            });
            Ok(Once::Value(value))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::testing::TestApp;

    #[derive(Hash, PartialEq, Eq)]
    struct Key(u32);

    /// Inside a scope a key is computed once; without one, every time; after the scope ends, again.
    #[test]
    fn a_value_is_computed_once_per_scope() {
        let t = TestApp::new();
        t.read(|ctx| {
            let calls = Cell::new(0);
            let compute = || {
                calls.set(calls.get() + 1);
                Ok(calls.get())
            };
            assert_eq!(remember(ctx, Key(1), compute)?, 1);
            assert_eq!(remember(ctx, Key(1), compute)?, 2);
            {
                let _memo = CallMemo::enter(ctx);
                assert!(CallMemo::is_open(ctx));
                assert_eq!(remember(ctx, Key(1), compute)?, 3);
                assert_eq!(remember(ctx, Key(1), compute)?, 3);
                // another key, another value
                assert_eq!(remember(ctx, Key(2), compute)?, 4);
                {
                    // A nested scope changes nothing and does not end the memo.
                    let _inner = CallMemo::enter(ctx);
                    assert_eq!(remember(ctx, Key(1), compute)?, 3);
                }
                assert_eq!(remember(ctx, Key(1), compute)?, 3);
            }
            assert!(!CallMemo::is_open(ctx));
            assert_eq!(remember(ctx, Key(1), compute)?, 5);
            Ok(())
        });
    }

    /// A write on the connection inside the scope makes the memo forget what it read.
    #[test]
    fn a_write_inside_the_scope_forgets_the_values() {
        let t = TestApp::new();
        t.read(|ctx| {
            let calls = Cell::new(0);
            let compute = || {
                calls.set(calls.get() + 1);
                Ok(calls.get())
            };
            let _memo = CallMemo::enter(ctx);
            assert_eq!(remember(ctx, Key(1), compute)?, 1);
            assert_eq!(remember(ctx, Key(1), compute)?, 1);
            ctx.conn().execute_batch(
                "CREATE TEMP TABLE memo_probe(x); INSERT INTO memo_probe VALUES (1);",
            )?;
            assert_eq!(remember(ctx, Key(1), compute)?, 2);
            assert_eq!(remember(ctx, Key(1), compute)?, 2);
            Ok(())
        });
    }

    /// In the scope of a replay the reads of the contract outlive a write declared to touch entries
    /// alone and no other; what the scope remembers otherwise outlives none.
    #[test]
    fn a_replay_keeps_its_reads_over_entries_only() {
        let t = TestApp::new();
        t.read(|ctx| {
            let conn = ctx.conn();
            conn.execute_batch("CREATE TEMP TABLE memo_probe(x);")?;
            let write = || -> Result<()> {
                conn.execute_batch("INSERT INTO memo_probe VALUES (1);")?;
                Ok(())
            };
            let calls = Cell::new(0);
            let compute = || {
                calls.set(calls.get() + 1);
                Ok(calls.get())
            };
            assert_eq!(replayed(ctx, Key(1), compute)?, None);
            {
                let _plain = CallMemo::enter(ctx);
                assert_eq!(replayed(ctx, Key(1), compute)?, None, "no replay");
            }
            let memo = CallMemo::replay(conn);
            assert_eq!(replayed(ctx, Key(1), compute)?, Some(1));
            assert_eq!(remember(ctx, Key(1), compute)?, 2);
            assert_eq!(replayed(ctx, Key(1), compute)?, Some(1));
            memo.over_entries(conn, write)?;
            assert_eq!(replayed(ctx, Key(1), compute)?, Some(1));
            assert_eq!(remember(ctx, Key(1), compute)?, 3);
            write()?;
            // A write before that nobody declared: the next declared one does not hide it.
            memo.over_entries(conn, write)?;
            assert_eq!(replayed(ctx, Key(1), compute)?, Some(4));
            // The scope of a computation that captures its own input takes nothing from here.
            CallMemo::isolated(ctx, || {
                assert_eq!(replayed(ctx, Key(1), compute).unwrap(), None);
            });
            drop(memo);
            assert_eq!(replayed(ctx, Key(1), compute)?, None);
            Ok(())
        });
    }
}
