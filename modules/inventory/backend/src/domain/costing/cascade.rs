//! Where a correction of a cost goes at the moment of the receipt that made it, over all the keys
//! at once ([`follow`]).
//!
//! Transfers whose units covered one another's shortages pass a correction round the keys. A run
//! that replays one key after another ([`crate::calculators::costing::run`]) writes the correction
//! of every key before it reaches the next one. When a receipt changes such a correction, the
//! former one is still stored at the keys further on: it goes on round the ring, and its
//! cancellation follows it one step behind, until the units run out. The number of the steps then
//! depends on the quantity of the goods, a thousandth of a unit for each lap. Followed from the
//! receipt over the states of the keys before it, the way has only the steps that stay in the
//! books.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use module_sdk_ledger::InventoryMethod;
use module_sdk_ledger::prelude::*;

use super::chain::CoverUnits;
use super::state::{CostState, Cover};

/// How many steps of the way of the corrections of one receipt are followed ([`follow`]). Each step is
/// a correction that stays in the books, so a longer way (a ring without an end, or one that passes a
/// small remainder round and round) is refused, not written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// On the keys of one item: the other items of the document have ways of their own.
    pub item: usize,
    /// On all the keys. The steps of the items that have ended are held in memory together: the
    /// longest ways take up to some 75 KB a step until the document is posted.
    pub document: usize,
}

/// The limits of a posting. A document of 150 items, each in a ring of 169 steps, makes 25 350 steps
/// and is posted; a document may have about twice as many.
pub const LIMITS: Limits = Limits {
    item: 20_000,
    document: 50_000,
};

/// A correction that reaches a key: the request line that wrote it, the units and the amount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hop {
    pub origin: (Id, i64),
    pub units: CoverUnits,
    pub amount: Amount,
}

/// The way of the corrections of one receipt: what every key gets, in the order it applies it.
pub type Way<K> = BTreeMap<K, Vec<Hop>>;

/// How the way of a correction ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Followed<K: Ord> {
    /// All of it is known.
    Whole(Way<K>),
    /// It reached an issue whose correction needs the stored rows of other documents.
    Unknown,
    /// The way of an item has no end within the allowed `steps`; its key that got the most of them.
    Endless { key: K, steps: usize },
}

/// Where a correction of an issue goes on.
#[derive(Debug, PartialEq, Eq)]
pub enum Onward<K> {
    /// The key that received the goods, and the units there.
    To(K, CoverUnits),
    /// It stays with the issue: the goods left the stock.
    Stays,
    /// Only the stored rows of other documents tell ([`Followed::Unknown`]).
    Unknown,
}

/// The keys the corrections go over.
pub trait Keys<K> {
    /// The item of a key: its steps are counted apart from those of the others.
    fn item(&self, key: &K) -> Id;
    /// The state of a key at the receipt, before the corrections that are followed.
    fn state(&mut self, key: &K) -> Result<(InventoryMethod, CostState)>;
    /// Where a correction made on `key` goes on.
    fn onward(&mut self, key: &K, cover: &Cover) -> Result<Onward<K>>;
}

/// The key of the item of `key` that got the most corrections on `way`; `key` if there is none.
fn most_corrected<K: Clone>(keys: &impl Keys<K>, way: &Way<K>, key: K) -> K {
    let item = keys.item(&key);
    let same = way.iter().filter(|(k, _)| keys.item(k) == item);
    match same.max_by_key(|(_, hops)| hops.len()) {
        Some((most, _)) => most.clone(),
        None => key,
    }
}

/// The steps of the way so far.
struct Steps {
    limits: Limits,
    items: BTreeMap<Id, usize>,
    document: usize,
}

impl Steps {
    /// Counts `more` steps on the keys of `item`. Returns the limit they are beyond, if any.
    fn beyond(&mut self, item: Id, more: usize) -> Option<usize> {
        let made = self.items.entry(item).or_default();
        *made += more;
        self.document += more;
        if *made > self.limits.item {
            Some(self.limits.item)
        } else {
            (self.document > self.limits.document).then_some(self.limits.document)
        }
    }
}

/// Items whose corrections reach one another: a product takes a share of the cost of its materials.
/// Most items are alone.
struct Group<K> {
    items: BTreeSet<Id>,
    first: Way<K>,
}

/// How the way of a group ended.
enum Walked<K> {
    /// It took `steps`; `None` if only a part of it is known ([`Onward::Unknown`]).
    Ended {
        way: Option<Way<K>>,
        steps: usize,
    },
    /// It goes on to items that are not in the group.
    Reached(BTreeSet<Id>),
    Endless {
        key: K,
        steps: usize,
    },
}

/// A group whose way has ended ([`Walked::Ended`]).
struct Done<K> {
    group: Group<K>,
    way: Option<Way<K>>,
    steps: usize,
}

/// Follows the corrections `first` from key to key within `limits`. The corrections of one depth
/// are applied before those they cause, on a key by the line that wrote them, as
/// [`super::Event::sort_key`] orders the stored ones.
///
/// The items go one after another, so the states of one are freed before the next, and an item
/// without an end is told before the others are followed. Items that do not reach one another have
/// no key in common, so every key gets the same as if they went side by side; items that do are
/// followed together from the start.
///
/// The answer does not depend on the order of the items: a way without an end is told
/// ([`Followed::Endless`]) even if a part of another one is unknown.
pub fn follow<K: Ord + Clone>(
    keys: &mut impl Keys<K>,
    first: Way<K>,
    limits: Limits,
) -> Result<Followed<K>> {
    let mut waiting = groups(keys, first);
    let mut done: Vec<Done<K>> = Vec::new();
    while let Some(mut group) = waiting.pop_front() {
        let steps = Steps {
            limits,
            items: BTreeMap::new(),
            document: done.iter().map(|d| d.steps).sum(),
        };
        match walk(keys, &group, steps)? {
            Walked::Ended { way, steps } => done.push(Done { group, way, steps }),
            Walked::Reached(items) => {
                let ended = done.extract_if(.., |d| !d.group.items.is_disjoint(&items));
                let ended: Vec<Group<K>> = ended.map(|d| d.group).collect();
                let (reached, others) = waiting
                    .into_iter()
                    .partition::<Vec<_>, _>(|g| !g.items.is_disjoint(&items));
                group.items.extend(items);
                for other in ended.into_iter().chain(reached) {
                    group.items.extend(other.items);
                    group.first.extend(other.first);
                }
                waiting = others.into();
                waiting.push_front(group);
            }
            Walked::Endless { key, steps } => return Ok(Followed::Endless { key, steps }),
        }
    }
    let ways: Option<Vec<Way<K>>> = done.into_iter().map(|d| d.way).collect();
    Ok(match ways {
        Some(ways) => Followed::Whole(ways.into_iter().flatten().collect()),
        None => Followed::Unknown,
    })
}

/// The corrections `first` by the item of their key.
fn groups<K: Ord>(keys: &impl Keys<K>, first: Way<K>) -> VecDeque<Group<K>> {
    let mut items: BTreeMap<Id, Way<K>> = BTreeMap::new();
    for (key, hops) in first {
        items.entry(keys.item(&key)).or_default().insert(key, hops);
    }
    let group = |(item, first)| Group {
        items: BTreeSet::from([item]),
        first,
    };
    items.into_iter().map(group).collect()
}

/// The way of the corrections of `group`. A correction whose further way is unknown is left there, and
/// the others are followed on.
fn walk<K: Ord + Clone>(
    keys: &mut impl Keys<K>,
    group: &Group<K>,
    mut steps: Steps,
) -> Result<Walked<K>> {
    let mut states: BTreeMap<K, (InventoryMethod, CostState)> = BTreeMap::new();
    let mut way: Way<K> = BTreeMap::new();
    let mut layer = group.first.clone();
    let mut known = true;
    while !layer.is_empty() {
        let mut next: Way<K> = BTreeMap::new();
        for (key, mut hops) in layer {
            hops.sort_by_key(|h| h.origin);
            let held = match states.entry(key.clone()) {
                Entry::Occupied(known) => known.into_mut(),
                Entry::Vacant(new) => new.insert(keys.state(&key)?),
            };
            if let Some(steps) = steps.beyond(keys.item(&key), hops.len()) {
                let key = most_corrected(keys, &way, key);
                return Ok(Walked::Endless { key, steps });
            }
            known &= pass_on(keys, &key, held, &hops, &mut next)?;
            way.entry(key).or_default().extend(hops);
        }
        let reached: BTreeSet<Id> = next.keys().map(|key| keys.item(key)).collect();
        if !reached.is_subset(&group.items) {
            return Ok(Walked::Reached(reached));
        }
        layer = next;
    }
    Ok(Walked::Ended {
        steps: way.values().map(Vec::len).sum(),
        way: known.then_some(way),
    })
}

/// Applies the corrections `hops` to the state of `key` and adds those they cause to `next`. Returns
/// whether it is known where all of them go on ([`Onward::Unknown`]).
fn pass_on<K: Ord>(
    keys: &mut impl Keys<K>,
    key: &K,
    (method, state): &mut (InventoryMethod, CostState),
    hops: &[Hop],
    next: &mut Way<K>,
) -> Result<bool> {
    let mut known = true;
    for hop in hops {
        for cover in state.correct(*method, &hop.units, hop.amount) {
            if cover.delta.is_zero() {
                continue;
            }
            match keys.onward(key, &cover)? {
                Onward::To(to, units) => next.entry(to).or_default().push(Hop {
                    origin: (cover.issue.recorder, cover.issue.line),
                    units,
                    amount: cover.delta,
                }),
                Onward::Stays => {}
                Onward::Unknown => known = false,
            }
        }
    }
    Ok(known)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::costing::chain::{Chain, Positions, Taken};
    use crate::domain::costing::{IssueRef, Portion, Tag};
    use pretty_assertions::assert_eq;

    fn moment(seq: i64) -> Moment {
        Moment::new(chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(), seq)
    }

    fn issue(n: u8) -> IssueRef {
        IssueRef {
            recorder: Id::from_u128(u128::from(n)),
            line: 1,
            moment: moment(i64::from(n)),
        }
    }

    /// `goods` thousandths of the provisional units of `source`.
    fn units(source: IssueRef, goods: i64) -> CoverUnits {
        CoverUnits {
            source,
            positions: Positions::span(Qty::from_scaled(goods)),
            keep: Positions::default(),
            provisional: None,
            path: Vec::new(),
            whole: false,
            depth: 1,
        }
    }

    /// Keys in a ring: the issue `n` of the key `n` holds all the units and moves them to the next
    /// one. `whole` rings are those of a product that came back as its own material.
    struct Ring {
        keys: u8,
        whole: bool,
    }

    impl Keys<u8> for Ring {
        fn item(&self, _: &u8) -> Id {
            Id::from_u128(1)
        }

        fn state(&mut self, key: &u8) -> Result<(InventoryMethod, CostState)> {
            let source = issue((*key + self.keys - 1) % self.keys);
            let all = Positions::span(Qty::from_scaled(1000));
            Ok((
                InventoryMethod::Average,
                CostState {
                    chains: vec![Chain {
                        source,
                        whole: self.whole,
                        until: None,
                        takers: vec![Taken {
                            by: Some(issue(*key)),
                            positions: all.clone(),
                            alias: Positions::default(),
                        }],
                    }],
                    ..CostState::default()
                },
            ))
        }

        fn onward(&mut self, key: &u8, cover: &Cover) -> Result<Onward<u8>> {
            Ok(Onward::To(
                (*key + 1) % self.keys,
                CoverUnits {
                    source: issue(*key),
                    whole: self.whole,
                    depth: cover.depth,
                    path: cover.path.clone(),
                    ..units(issue(*key), 1000)
                },
            ))
        }
    }

    fn first(whole: bool) -> Way<u8> {
        let hop = Hop {
            origin: (Id::from_u128(9), 1),
            units: CoverUnits {
                whole,
                ..units(issue(2), 1000)
            },
            amount: Amount::from_scaled(500),
        };
        BTreeMap::from([(0, vec![hop])])
    }

    fn limits(item: usize, document: usize) -> Limits {
        Limits { item, document }
    }

    #[test]
    fn a_way_ends_when_the_units_are_corrected() {
        let ring = &mut Ring {
            keys: 3,
            whole: false,
        };
        let Followed::Whole(way) = follow(ring, first(false), LIMITS).unwrap() else {
            panic!("the way has no end");
        };
        // Every key passes the units on once, and the first one gets them back.
        assert_eq!(
            way.iter().map(|(k, h)| (*k, h.len())).collect::<Vec<_>>(),
            vec![(0, 2), (1, 1), (2, 1)]
        );
    }

    #[test]
    fn a_ring_without_an_end_is_told_in_the_allowed_steps() {
        let ring = &mut Ring {
            keys: 3,
            whole: true,
        };
        let followed = follow(ring, first(true), limits(1_000, 1_000)).unwrap();
        assert_eq!(
            followed,
            Followed::Endless {
                key: 0,
                steps: 1_000
            }
        );
    }

    /// The items of [`Rings`].
    #[derive(Clone, Copy)]
    enum Items {
        /// A ring has an item of its own.
        Ring,
        /// All the rings have one item.
        One,
        /// A key has an item of its own: the corrections go from item to item.
        Key,
    }

    /// How the corrections of a ring end.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum End {
        /// After four steps ([`a_way_ends_when_the_units_are_corrected`]).
        Whole,
        Endless,
        /// Nobody knows where they go from the second key.
        Unknown,
    }

    /// Rings of three keys: the keys of the ring `n` are those from `n` × [`Rings::KEYS`] on.
    struct Rings<'a> {
        ends: &'a [End],
        items: Items,
        /// The corrections passed on.
        passed: usize,
    }

    impl Rings<'_> {
        const KEYS: u8 = 10;

        /// The number of the ring of `key`, the ring and the key in it.
        fn split(&self, key: u8) -> (u8, Ring, u8) {
            let n = key / Self::KEYS;
            let whole = self.ends[usize::from(n)] == End::Endless;
            (n, Ring { keys: 3, whole }, key % Self::KEYS)
        }
    }

    impl Keys<u8> for Rings<'_> {
        fn item(&self, key: &u8) -> Id {
            let item = match self.items {
                Items::Ring => key / Self::KEYS,
                Items::One => 0,
                Items::Key => *key,
            };
            Id::from_u128(u128::from(item))
        }
        fn state(&mut self, key: &u8) -> Result<(InventoryMethod, CostState)> {
            let (_, mut ring, key) = self.split(*key);
            ring.state(&key)
        }
        fn onward(&mut self, key: &u8, cover: &Cover) -> Result<Onward<u8>> {
            self.passed += 1;
            let (n, mut ring, key) = self.split(*key);
            if key == 1 && self.ends[usize::from(n)] == End::Unknown {
                return Ok(Onward::Unknown);
            }
            Ok(match ring.onward(&key, cover)? {
                Onward::To(to, units) => Onward::To(n * Self::KEYS + to, units),
                other @ (Onward::Stays | Onward::Unknown) => other,
            })
        }
    }

    /// Follows the rings that end so, and counts the corrections passed on.
    fn follow_rings(ends: &[End], items: Items, limits: Limits) -> (Followed<u8>, usize) {
        let mut rings = Rings {
            ends,
            items,
            passed: 0,
        };
        let start = |(n, end): (u8, &End)| {
            let hops = first(*end == End::Endless).remove(&0).unwrap();
            (n * Rings::KEYS, hops)
        };
        let all = (0..).zip(ends).map(start).collect();
        let followed = follow(&mut rings, all, limits).unwrap();
        (followed, rings.passed)
    }

    /// How many corrections every key got; `None` if the way is not known whole.
    fn counts(followed: Followed<u8>) -> Option<Vec<(u8, usize)>> {
        match followed {
            Followed::Whole(way) => Some(way.iter().map(|(k, h)| (*k, h.len())).collect()),
            Followed::Unknown | Followed::Endless { .. } => None,
        }
    }

    /// Two rings of different items take eight steps and end within the five steps allowed for each
    /// item; two rings of one item do not.
    #[test]
    fn the_steps_of_every_item_are_counted_apart() {
        let two = |items| counts(follow_rings(&[End::Whole; 2], items, limits(5, 100)).0);
        assert_eq!(
            two(Items::Ring),
            Some(vec![(0, 2), (1, 1), (2, 1), (10, 2), (11, 1), (12, 1)])
        );
        assert_eq!(two(Items::One), None);
    }

    /// Twenty rings of four steps make eighty: as many as the document may have, or one more.
    #[test]
    fn the_steps_of_a_document_have_a_limit_of_their_own() {
        let twenty = |document| follow_rings(&[End::Whole; 20], Items::Ring, limits(5, document)).0;
        assert_eq!(counts(twenty(80)).unwrap().len(), 60);
        assert!(matches!(twenty(79), Followed::Endless { steps: 79, .. }));
    }

    /// Twenty items without an end cost as much as one: the first one is refused.
    #[test]
    fn many_items_without_an_end_take_the_steps_of_one() {
        let passed = |ends: &[End]| {
            let (followed, passed) = follow_rings(ends, Items::Ring, limits(1_000, 3_000));
            assert!(matches!(followed, Followed::Endless { steps: 1_000, .. }));
            passed
        };
        assert_eq!(passed(&[End::Endless; 20]), passed(&[End::Endless]));
    }

    /// An unknown way does not hide one without an end, whichever item comes first and whether or
    /// not they are followed together. Without such a one the way is unknown, and its steps count for
    /// the document in either order.
    #[test]
    fn an_unknown_way_and_one_without_an_end_are_told_in_any_order() {
        let ended = |ends: [End; 2], items| {
            let [a, b] = ends;
            let limits = limits(100, 150);
            [[a, b], [b, a]].map(|ends| match follow_rings(&ends, items, limits).0 {
                Followed::Whole(_) => End::Whole,
                Followed::Unknown => End::Unknown,
                Followed::Endless { .. } => End::Endless,
            })
        };
        for items in [Items::Ring, Items::One, Items::Key] {
            let both = ended([End::Unknown, End::Endless], items);
            assert!(both == [End::Endless; 2]);
            let both = ended([End::Unknown, End::Whole], items);
            assert!(both == [End::Unknown; 2]);
        }
        // Two steps of the unknown way and four of the other one.
        for (document, refused) in [(6, false), (5, true)] {
            for ends in [[End::Unknown, End::Whole], [End::Whole, End::Unknown]] {
                let (followed, _) = follow_rings(&ends, Items::Ring, limits(100, document));
                assert_eq!(matches!(followed, Followed::Endless { .. }), refused);
            }
        }
    }

    /// The corrections that go from item to item come out the same as within one item, whichever of
    /// the items is followed first.
    #[test]
    fn items_that_reach_one_another_are_followed_together() {
        let ways = |items| follow_rings(&[End::Whole; 3], items, limits(100, 100)).0;
        assert_eq!(ways(Items::Key), ways(Items::One));
        // The corrections start on two keys of one ring: the first one reaches the second.
        let mut both = first(false);
        let second = Hop {
            units: units(issue(0), 1000),
            ..both[&0][0].clone()
        };
        both.insert(1, vec![second]);
        let ways = |items| {
            let rings = &mut Rings {
                ends: &[End::Whole],
                items,
                passed: 0,
            };
            follow(rings, both.clone(), limits(100, 100)).unwrap()
        };
        assert_eq!(ways(Items::Key), ways(Items::One));
    }

    #[test]
    fn an_issue_whose_correction_needs_stored_rows_leaves_the_way_unknown() {
        struct Split(Ring);
        impl Keys<u8> for Split {
            fn item(&self, key: &u8) -> Id {
                self.0.item(key)
            }
            fn state(&mut self, key: &u8) -> Result<(InventoryMethod, CostState)> {
                self.0.state(key)
            }
            fn onward(&mut self, _: &u8, _: &Cover) -> Result<Onward<u8>> {
                Ok(Onward::Unknown)
            }
        }
        let split = &mut Split(Ring {
            keys: 3,
            whole: false,
        });
        let followed = follow(split, first(false), LIMITS).unwrap();
        assert_eq!(followed, Followed::Unknown);
    }

    #[test]
    fn a_layer_on_hand_keeps_the_correction() {
        struct OnHand;
        impl Keys<u8> for OnHand {
            fn item(&self, _: &u8) -> Id {
                Id::from_u128(1)
            }
            fn state(&mut self, _: &u8) -> Result<(InventoryMethod, CostState)> {
                let mut state = CostState::default();
                state.receive(
                    InventoryMethod::Average,
                    Portion {
                        tags: vec![Tag {
                            source: issue(2),
                            positions: Positions::span(Qty::from_scaled(1000)),
                            whole: false,
                            until: None,
                        }],
                        ..Portion::new(None, Qty::from_scaled(1000), Amount::from_scaled(3000))
                    },
                );
                Ok((InventoryMethod::Average, state))
            }
            fn onward(&mut self, _: &u8, _: &Cover) -> Result<Onward<u8>> {
                panic!("nothing left the key")
            }
        }
        assert_eq!(
            follow(&mut OnHand, first(false), LIMITS).unwrap(),
            Followed::Whole(first(false))
        );
    }
}
