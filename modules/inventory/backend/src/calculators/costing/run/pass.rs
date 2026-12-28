//! One pass over a key ([`CostingRun::pass`]): the events before the dirty moment only restore the
//! state, those from it on are costed again and their requests rewritten.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Ref};

use super::cover;
use super::{CHECKPOINT_EVERY, CostingRun, EarlyIssue, Mode, ReqRows, WasteExcess, brought_later};
use crate::domain::costing::{
    CostState, Cover, Event, EventKind, IssueRef, Outcome, Portion, RequestKind, StockKey, Target,
    apply_event, issue_ref, request_kind, transfer_target,
};
use crate::queries::costing_state::return_cost;
use crate::queries::{costing_checkpoints as checkpoints, costing_events};

/// A request line: the document and the number of the line.
type LineRef = (Id, i64);

/// The issues whose rows are written only at the end of the pass, because a receipt may still
/// correct their cost.
#[derive(Default)]
pub(super) struct Held {
    rows: BTreeMap<LineRef, ReqRows>,
    /// The moments when the shortages of the pass's issues were covered in full.
    closed: BTreeMap<LineRef, Moment>,
    /// The issues whose shortage provisional units of other issues covered.
    standing: BTreeSet<LineRef>,
}

impl Held {
    /// Records the covers of the pass's own shortages made by an event at `at`; `state` is the state
    /// after it.
    fn note_covers(&mut self, covers: &[Cover], at: Moment, state: &CostState) {
        for cover in covers.iter().filter(|c| c.issue == c.source) {
            let line = (cover.issue.recorder, cover.issue.line);
            if !cover.standing.is_empty() {
                self.standing.insert(line);
            }
            // Records the moment the shortage was covered in full. A later amount that the key
            // passes on to the issue without positions (`CostState::last_out`) does not move this
            // moment, because the issue's provisional positions are dropped from then on
            // (`CostState::prune`).
            if !is_short(state, cover.issue) {
                self.closed.entry(line).or_insert(at);
            }
        }
    }
}

/// The states of a key captured on the way: the checkpoints and the probes a verification asked for.
struct Trail {
    probes: Vec<Moment>,
    next_probe: usize,
    month: Option<Period>,
    since_checkpoint: usize,
    previous: Option<Moment>,
}

impl Trail {
    fn new(probes: Vec<Moment>, start: Option<Moment>) -> Self {
        Trail {
            probes,
            next_probe: 0,
            month: start.map(|m| Period::of(m.date)),
            since_checkpoint: 0,
            previous: None,
        }
    }
}

/// Whether the shortage of `issue` is still open.
fn is_short(state: &CostState, issue: IssueRef) -> bool {
    state.short.iter().any(|s| s.issue == Some(issue))
}

impl CostingRun<'_, '_, '_> {
    /// Makes one pass over a key from `from`. If the pass has to start again, returns the moment to
    /// start from ([`CostingRun::restart`]); nothing of the key is written in that case.
    pub(super) fn pass(&mut self, key: &StockKey, from: Moment) -> Result<Option<Moment>> {
        self.written.clear();
        let (start, mut state) = self.restore(key, from)?;
        self.forget_findings(key, from);
        let read = self.tx.read();
        let mut events =
            costing_events::load_events(&read, &self.layouts, &self.org, key, start, None, None)?;
        self.ahead.put(key, start, &mut events);
        // saturate: a key with no requested probes has no states to capture
        let mut trail = Trail::new(self.probes.remove(key).unwrap_or_default(), start);

        let mut held = Held::default();
        let dirty = events.partition_point(|e| e.moment < from);
        let (before, after) = events.split_at(dirty);
        for ev in before {
            self.capture(key, &mut trail, ev, &state)?;
            let method = self.method(key, ev.moment.date)?;
            let cost = self.cost_of_return(&held, ev)?;
            apply_event(&mut state, method, ev, cost)?;
        }

        if let Some(earlier) = self.restart(key, &state, from, after)? {
            self.probes.insert(key.clone(), trail.probes);
            return Ok(Some(earlier));
        }
        for (i, ev) in after.iter().enumerate() {
            self.capture(key, &mut trail, ev, &state)?;
            let method = self.method(key, ev.moment.date)?;
            let cost = self.cost_of_return(&held, ev)?;
            self.note_shortage(key, &state, ev, &after[i + 1..])?;

            let unanswered = state.unanswered();
            let applied = apply_event(&mut state, method, ev, cost)?;
            if state.unanswered() > unanswered {
                return Err(self.unanswered_movement(key, ev)?);
            }
            self.book_covers(key, &mut held.rows, ev, &applied.covers)?;
            held.note_covers(&applied.covers, ev.moment, &state);
            if let (EventKind::Request(req), Some(outcome)) = (&ev.kind, applied.outcome) {
                self.write_outcome(key, &mut held, &state, req, outcome)?;
            }
        }

        self.flush(key, held, &state)?;
        for &moment in &trail.probes[trail.next_probe..] {
            self.probe_states
                .insert((key.clone(), moment), state.clone());
        }
        Ok(None)
    }

    /// The state to replay from: the latest checkpoint not after `from`, or nothing for a full
    /// recalculation. The checkpoints that the pass will take again are deleted.
    fn restore(&mut self, key: &StockKey, from: Moment) -> Result<(Option<Moment>, CostState)> {
        let restored = self.checkpoint(key, from)?;
        let keep_until = match self.mode {
            Mode::Incremental => Some(from),
            Mode::Full => None,
        };
        checkpoints::delete_checkpoints_after(self.tx, &self.org, key, keep_until)?;
        Ok(restored)
    }

    /// The latest checkpoint of a key not after `from`, or its empty state for a full
    /// recalculation.
    pub(super) fn checkpoint(
        &self,
        key: &StockKey,
        from: Moment,
    ) -> Result<(Option<Moment>, CostState)> {
        let checkpoint = match self.mode {
            Mode::Incremental => {
                checkpoints::checkpoint_at_or_before(&self.tx.read(), &self.org, key, from)?
            }
            Mode::Full => None,
        };
        Ok(match checkpoint {
            Some((moment, state)) => (Some(moment), state),
            None => (None, CostState::default()),
        })
    }

    /// Forgets what the earlier passes over the key found from `from` on: this pass finds it anew.
    fn forget_findings(&mut self, key: &StockKey, from: Moment) {
        if let Some(early) = self.early.get_mut(key) {
            early.retain(|e| e.moment < from);
        }
        if let Some(waste) = self.waste.get_mut(key) {
            waste.retain(|w| w.moment < from);
        }
        if self.short.get(key).is_some_and(|m| *m >= from) {
            self.short.remove(key);
        }
    }

    /// Captures the state just before `ev`: for the probes up to its moment, and as a checkpoint at
    /// the start of a month and after every [`CHECKPOINT_EVERY`] events.
    fn capture(
        &mut self,
        key: &StockKey,
        trail: &mut Trail,
        ev: &Event,
        state: &CostState,
    ) -> Result<()> {
        while let Some(&probe) = trail.probes.get(trail.next_probe)
            && probe <= ev.moment
        {
            self.probe_states
                .insert((key.clone(), probe), state.clone());
            trail.next_probe += 1;
        }

        // Checkpoints are taken only before the first event of a moment: the state then contains
        // exactly the events before that moment.
        if trail.previous != Some(ev.moment) {
            let month = Period::of(ev.moment.date);
            let checkpoint = if trail.month.is_some_and(|m| month > m) {
                Some(Moment::start_of(month.first_day()))
            } else if trail.since_checkpoint >= CHECKPOINT_EVERY {
                Some(ev.moment)
            } else {
                None
            };
            if let Some(at) = checkpoint {
                checkpoints::save_checkpoint(self.tx, &self.org, key, at, state)?;
                trail.since_checkpoint = 0;
            }
            trail.month = Some(month);
            trail.previous = Some(ev.moment);
        }
        trail.since_checkpoint += 1;
        Ok(())
    }

    /// The cost of a customer return: its share of what the sale has written off before it. Sale
    /// lines that this pass still holds (an open shortage) are read from the pass, not from their
    /// stale stored rows. `None` for an event that is not a return.
    pub(super) fn cost_of_return(&self, held: &Held, ev: &Event) -> Result<Option<Amount>> {
        let EventKind::Request(req) = &ev.kind else {
            return Ok(None);
        };
        let RequestKind::ReturnOf(of) = request_kind(&req.request)? else {
            return Ok(None);
        };
        let item = Ref::new(req.request.item);
        let unwritten = self.unwritten(&held.rows, &AnyDocRef(of), &item, ev.moment)?;
        return_cost(&self.tx.read(), &self.layouts, req, &of, &unwritten)
    }

    /// Notes an issue of more than is on hand before it (its cost lacks the missing units), and
    /// whether a later line of its own document brings the goods (`rest` holds the events after it).
    fn note_shortage(
        &mut self,
        key: &StockKey,
        state: &CostState,
        ev: &Event,
        rest: &[Event],
    ) -> Result<()> {
        let EventKind::Request(req) = &ev.kind else {
            return Ok(());
        };
        let issues = match request_kind(&req.request)? {
            RequestKind::Issue | RequestKind::Batch(_) => true,
            RequestKind::ReturnOf(_) | RequestKind::Revalue(_) => false,
        };
        if !issues || req.request.qty <= state.qty() {
            return Ok(());
        }

        self.short.entry(key.clone()).or_insert(ev.moment);
        if brought_later(rest, ev.recorder, ev.moment)? {
            self.early.entry(key.clone()).or_default().push(EarlyIssue {
                moment: ev.moment,
                recorder: ev.recorder,
                line: req.request.line_no,
                on_hand: state.qty(),
                qty: req.request.qty,
            });
        }
        Ok(())
    }

    /// Writes the rows of a request by its outcome; an issue whose cost may still change is held
    /// until the end of the pass.
    fn write_outcome(
        &mut self,
        key: &StockKey,
        held: &mut Held,
        state: &CostState,
        req: &StoredCostingRequest,
        outcome: Outcome,
    ) -> Result<()> {
        match outcome {
            Outcome::Issued(portions) => self.write_issue(key, held, state, req, &portions),
            Outcome::Revalued(revaluations) => {
                let movements = self.revalue_movements(key, req, &revaluations)?;
                let entries = self.revalue_entries(key, req, &revaluations)?;
                self.sync_request(key, req, movements, entries, None)
            }
            Outcome::Received(portion) => {
                let movements = vec![self.return_movement(key, req, &portion)?];
                let entries = self.return_entry(key, req, &portion)?.into_iter().collect();
                self.sync_request(key, req, movements, entries, None)
            }
        }
    }

    fn write_issue(
        &mut self,
        key: &StockKey,
        held: &mut Held,
        state: &CostState,
        req: &StoredCostingRequest,
        portions: &[Portion],
    ) -> Result<()> {
        // A transfer that moved (another receiver or moment) or disappeared has lost its previous
        // derived receipt along with the document's movements. The engine reports the receiver's key
        // to this calculator, so nothing is tracked here.
        let target = transfer_target(self.tx.app(), req)?;
        self.note_waste_excess(key, req, portions, target.as_ref());
        let movements = self.cost_movements(key, req, portions, target.as_ref())?;
        let entries = self.cost_entries(key, req, portions, target.as_ref())?;

        // An issue that left a shortage open or took provisional units of another issue is written
        // at the end of the pass, because a receipt may still correct its cost. The same applies to
        // an issue that took the last units: a correction that reaches the key when it has no goods
        // is passed on to it (`CostState::last_out`). Any other issue is written immediately.
        let by = issue_ref(req);
        let own_short = is_short(state, by);
        if !(own_short || state.is_taker(by) || state.last_out == Some(by)) {
            return self.sync_request(key, req, movements, entries, target.as_ref());
        }
        let taken_until = portions
            .iter()
            .flat_map(|p| &p.tags)
            .filter(|t| t.source != by)
            .map(|t| t.until)
            .collect();
        held.rows.insert(
            (req.recorder_id, req.request.line_no),
            ReqRows {
                req: req.clone(),
                target,
                movements,
                entries,
                own_short,
                taken_until,
            },
        );
        Ok(())
    }

    /// Notes a receipt valued by its issue whose returnable waste is worth more than the issue.
    fn note_waste_excess(
        &mut self,
        key: &StockKey,
        req: &StoredCostingRequest,
        portions: &[Portion],
        target: Option<&Target>,
    ) {
        let Some(Target::Receive(spec)) = target else {
            return;
        };
        let total: Amount = portions.iter().map(|p| p.amount).sum();
        let waste: Amount = spec.less.iter().map(|w| w.amount).sum();
        if spec.fixed.is_none() && waste > total {
            self.waste
                .entry(key.clone())
                .or_default()
                .push(WasteExcess {
                    moment: req.moment,
                    line: req.request.line_no,
                    waste,
                    total,
                });
        }
    }

    /// Writes the rows of the pass's issues that left a shortage open or took provisional units:
    /// once, whole, at the end of the pass. The rows include every correction the pass's receipts
    /// made, and the moment when the chain of the provisional units the issue passed on ends: when
    /// its own shortage is covered in full, and no sooner than the chains of the provisional units
    /// of other issues that covered it (they stand for its own, `domain::costing::chain`).
    fn flush(&mut self, key: &StockKey, held: Held, state: &CostState) -> Result<()> {
        let Held {
            rows,
            closed,
            standing,
        } = held;
        for mut r in rows.into_values() {
            let own = issue_ref(&r.req);
            let at = (own.recorder, own.line);
            let own_until = r.own_short.then(|| {
                if is_short(state, own) {
                    return None;
                }
                // Provisional units of another issue covered it. They stand for its own and their
                // correction may still come, so the chain stays open: its end would depend on the
                // end of theirs, and two transfers whose units covered each other's shortage would
                // wait for one another forever.
                if standing.contains(&at) {
                    return None;
                }
                closed.get(&at).copied()
            });
            cover::stamp_until(&mut r.movements, own, own_until, &r.taken_until)?;
            self.sync_request(key, &r.req, r.movements, r.entries, r.target.as_ref())?;
        }
        Ok(())
    }
}
