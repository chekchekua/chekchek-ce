//! The way of a correction over many keys, computed at once ([`CostingRun::foresee`]).
//!
//! A correction of a cost normally reaches the next key through the stored rows: a pass writes it,
//! and the worklist takes the key that received the goods. In a ring of transfers whose units
//! covered one another's shortages this repeats a change lap after lap
//! ([`crate::domain::costing::cascade`]). So a changed correction that has already passed
//! [`FAR`] keys does not make the next key dirty. The run settles everything before the receipt,
//! follows its corrections over the states of the keys, and the passes take them from there
//! instead of the stored rows. When the worklist is empty, the keys on the way are replayed over
//! the rows that were written: a pass that agrees with them writes nothing, and one that does not
//! starts the way again. The books therefore hold what the ordinary passes would write.
//!
//! The parts of a split issue take their share by the stored cost of the assembly
//! ([`CostingRun::split_amounts`]), so a way that reaches one stays with the ordinary passes.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use module_sdk_ledger::InventoryMethod;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::{COVER_UNITS, store};

use super::cover::receiver_units;
use super::pass::Held;
use super::{CostingRun, Limit, MovRow};
use crate::domain::costing::cascade::{Followed, Hop, Keys, LIMITS, Onward, Way, follow};
use crate::domain::costing::{
    CostState, Cover, Event, EventKind, IssueRef, StockKey, Target, apply_event, transfer_target,
};
use crate::queries::costing_events;

/// The number of keys a correction passes through the stored rows before its way is computed at
/// once. Ordinary chains of transfers are shorter and never come to it.
const FAR: u32 = 8;

/// The phase of the corrections in the order of events ([`Event`]).
const CORRECTIONS: u8 = 3;

/// What a run knows of the far corrections of its receipts, by the moment of the receipt.
#[derive(Default)]
pub(super) struct Ahead {
    /// The receipts whose far corrections have changed, with the keys that get them. The passes do
    /// not see the far corrections of these receipts.
    waiting: BTreeMap<Moment, BTreeSet<StockKey>>,
    /// The ways that are known: the document of the receipt (`None` when its corrections are gone)
    /// and what every key gets.
    known: BTreeMap<Moment, (Option<Id>, Way<StockKey>)>,
    /// The receipts whose corrections go through the ordinary passes.
    ordinary: BTreeSet<Moment>,
}

/// The far corrections of an issue by the moment of the receipt and the key that gets them.
type FarRows<'m> = BTreeMap<(Moment, StockKey), Vec<&'m MovRow>>;

/// How many keys the correction `m` on a receiving key has passed; `None` for any other row.
fn depth_of(m: &MovRow) -> Result<Option<u32>> {
    let Some(units) = m.chain.as_ref().and_then(|c| c.get(COVER_UNITS)) else {
        return Ok(None);
    };
    let Some(depth) = units.get("depth") else {
        return Ok(Some(0));
    };
    let depth: u32 = serde_json::from_value(depth.clone())
        .map_err(|e| Error::internal(format!("«{COVER_UNITS}» коригування, глибина: {e}")))?;
    Ok(Some(depth))
}

/// Whether `ev` is a correction that has passed [`FAR`] keys.
fn is_far(ev: &Event) -> bool {
    ev.phase == CORRECTIONS && ev.line >= i64::from(FAR)
}

impl Ahead {
    /// Puts what is known of the ways in place of the stored far corrections among the events of
    /// `key` from `start` on. The state of the checkpoint at `start` already has the earlier ones.
    pub(super) fn put(&self, key: &StockKey, start: Option<Moment>, events: &mut Vec<Event>) {
        if self.waiting.is_empty() && self.known.is_empty() {
            return;
        }
        events.retain(|e| {
            !is_far(e)
                || !(self.waiting.contains_key(&e.moment) || self.known.contains_key(&e.moment))
        });
        let replayed = self
            .known
            .iter()
            .filter(|(moment, _)| start.is_none_or(|start| **moment >= start));
        for (&moment, (by, way)) in replayed {
            let Some(recorder) = *by else {
                continue;
            };
            for (i, hop) in (0..).zip(way.get(key).into_iter().flatten()) {
                events.push(Event {
                    moment,
                    recorder,
                    phase: CORRECTIONS,
                    line: i64::from(hop.units.depth),
                    sub: 0,
                    origin: Some(hop.origin),
                    id: i,
                    kind: EventKind::Correction {
                        units: hop.units.clone(),
                        amount: hop.amount,
                    },
                });
            }
        }
        events.sort_by_key(Event::sort_key);
    }
}

impl CostingRun<'_, '_, '_> {
    /// Notes the far corrections among the rows of an issue that differ (`before` and `after` are
    /// its rows on other keys). Returns whether other rows differ too, so the keys that received
    /// the goods are dirty.
    pub(super) fn note_far(&mut self, before: &[MovRow], after: &[MovRow]) -> Result<bool> {
        let (near_before, far_before) = self.split_far(before)?;
        let (near_after, far_after) = self.split_far(after)?;
        let places: BTreeSet<&(Moment, StockKey)> =
            far_before.keys().chain(far_after.keys()).collect();
        for place in places {
            let (moment, key) = place;
            if far_before.get(place) != far_after.get(place)
                && !self.ahead.known.contains_key(moment)
            {
                let waiting = self.ahead.waiting.entry(*moment).or_default();
                waiting.insert(key.clone());
            }
        }
        Ok(near_before != near_after)
    }

    /// The rows of an issue on other keys: the far corrections by their moment and key, and the
    /// others.
    fn split_far<'m>(&self, rows: &'m [MovRow]) -> Result<(Vec<&'m MovRow>, FarRows<'m>)> {
        let mut near = Vec::new();
        let mut far = FarRows::new();
        for m in rows {
            let is_far = depth_of(m)?.is_some_and(|d| d >= FAR);
            match self.layouts.key_of(m)? {
                Some(key) if is_far && !self.ahead.ordinary.contains(&m.moment) => {
                    far.entry((m.moment, key)).or_default().push(m);
                }
                Some(_) | None => near.push(m),
            }
        }
        Ok((near, far))
    }

    /// Computes the next way if everything before its receipt is settled: no key is dirty from
    /// that moment or an earlier one. Returns whether there was one.
    pub(super) fn foresee_next(&mut self) -> Result<bool> {
        let dirty = self.queue.first().map(|(dirty, _)| *dirty);
        let Some(next) = self.ahead.waiting.first_entry() else {
            return Ok(false);
        };
        if dirty.is_some_and(|dirty| dirty <= *next.key()) {
            return Ok(false);
        }
        let (at, mut keys) = next.remove_entry();
        let stored = store::correction_receivers(&self.tx.read(), &self.layouts, &self.org, at)?;
        let by: BTreeSet<Id> = stored.iter().map(|(by, _)| *by).collect();
        keys.extend(stored.into_iter().map(|(_, key)| key));
        let found = match by.first() {
            Some(&document) if by.len() == 1 => self
                .foresee(at, document, &keys)?
                .map(|way| (Some(document), way)),
            // Several documents of one moment correct the keys: the ordinary passes tell them apart.
            Some(_) => None,
            // Every correction is gone.
            None => Some((None, Way::new())),
        };
        if let Some((document, mut way)) = found {
            // A key whose corrections are gone is on the way too, with none of them.
            for key in &keys {
                way.entry(key.clone()).or_default();
            }
            keys.extend(way.keys().cloned());
            self.ahead.known.insert(at, (document, way));
        } else {
            self.ahead.ordinary.insert(at);
        }
        for key in keys {
            self.enqueue(key, at);
        }
        Ok(true)
    }

    /// Forgets the ways and makes the keys on them dirty again, so that they are replayed over the
    /// rows that were written. Returns whether there was one.
    pub(super) fn check_foreseen(&mut self) -> bool {
        let known = std::mem::take(&mut self.ahead.known);
        let found = !known.is_empty();
        for (at, (_, way)) in known {
            for key in way.into_keys() {
                self.enqueue(key, at);
            }
        }
        found
    }

    /// The way of the corrections that the document `by` made at `at`, from those that have passed
    /// [`FAR`] keys on; `keys` are the keys that have its corrections. `None` if it goes through a
    /// split issue.
    fn foresee(
        &mut self,
        at: Moment,
        by: Id,
        keys: &BTreeSet<StockKey>,
    ) -> Result<Option<Way<StockKey>>> {
        let mut first: Way<StockKey> = BTreeMap::new();
        let mut world = World {
            run: self,
            at,
            by,
            targets: HashMap::new(),
        };
        for key in keys {
            let (_, reached) = world.before(key)?;
            if !reached.is_empty() {
                first.insert(key.clone(), reached);
            }
        }
        match follow(&mut world, first, LIMITS)? {
            Followed::Whole(way) => Ok(Some(way)),
            Followed::Unknown => Ok(None),
            Followed::Endless { key, steps } => {
                Err(self.shortage_refused(&key, at, Limit::Steps(steps)))
            }
        }
    }
}

/// The keys as they are at a receipt, before its far corrections.
struct World<'w, 'c, 't, 'a> {
    run: &'w mut CostingRun<'c, 't, 'a>,
    at: Moment,
    /// The document of the receipt.
    by: Id,
    /// Where the goods of the issues went.
    targets: HashMap<IssueRef, Option<Target>>,
}

impl World<'_, '_, '_, '_> {
    /// The state of `key`, and the corrections that have just passed [`FAR`] keys to it.
    fn before(&mut self, key: &StockKey) -> Result<((InventoryMethod, CostState), Vec<Hop>)> {
        let run = &mut *self.run;
        let (start, mut state) = run.checkpoint(key, self.at)?;
        let through = Moment::new(self.at.date, self.at.seq + 1);
        let events = costing_events::load_events(
            &run.tx.read(),
            &run.layouts,
            &run.org,
            key,
            start,
            Some(through),
            None,
        )?;
        let mut reached = Vec::new();
        for ev in &events {
            if (ev.moment, ev.recorder) > (self.at, self.by) {
                break;
            }
            if (ev.moment, ev.recorder) == (self.at, self.by) && is_far(ev) {
                if ev.line == i64::from(FAR)
                    && let EventKind::Correction { units, amount } = &ev.kind
                    && let Some(origin) = ev.origin
                {
                    reached.push(Hop {
                        origin,
                        units: units.clone(),
                        amount: *amount,
                    });
                }
                continue;
            }
            let method = run.method(key, ev.moment.date)?;
            let cost = run.cost_of_return(&Held::default(), ev)?;
            apply_event(&mut state, method, ev, cost)?;
        }
        state.prune(self.at);
        Ok(((run.method(key, self.at.date)?, state), reached))
    }

    fn target(&mut self, issue: IssueRef) -> Result<Option<Target>> {
        if let Some(known) = self.targets.get(&issue) {
            return Ok(known.clone());
        }
        let requests = self
            .run
            .tx
            .read()
            .recorder_costing_requests(&issue.recorder)?;
        let request = requests.iter().find(|r| r.request.line_no == issue.line);
        let target = match request {
            Some(r) => transfer_target(self.run.tx.app(), r)?,
            None => None,
        };
        self.targets.insert(issue, target.clone());
        Ok(target)
    }
}

impl Keys<StockKey> for World<'_, '_, '_, '_> {
    fn item(&self, key: &StockKey) -> Id {
        key.item
    }

    fn state(&mut self, key: &StockKey) -> Result<(InventoryMethod, CostState)> {
        Ok(self.before(key)?.0)
    }

    fn onward(&mut self, _key: &StockKey, cover: &Cover) -> Result<Onward<StockKey>> {
        let target = self.target(cover.issue)?;
        if matches!(target, Some(Target::Split(_))) {
            return Ok(Onward::Unknown);
        }
        Ok(match receiver_units(target.as_ref(), cover) {
            Some((to, units)) => Onward::To(to.clone(), units),
            None => Onward::Stays,
        })
    }
}
