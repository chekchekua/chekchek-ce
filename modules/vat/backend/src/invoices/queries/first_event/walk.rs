//! The walk over the timeline of a contract: the cover of the first event before and after every
//! document ([`walk`]).

use std::collections::BTreeMap;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::vat::cover::Cover;

use super::{DecreaseDate, Event, EventKind, Group, Step, vat_of};

/// Groups events (already in moment order) by document and moment.
pub fn group_events(events: Vec<Event>) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for e in events {
        match groups.last_mut() {
            Some(g) if g.recorder == e.recorder && g.moment == e.moment => g.events.push(e),
            _ => groups.push(Group {
                recorder: e.recorder,
                moment: e.moment,
                events: vec![e],
            }),
        }
    }
    groups
}

/// A decrease of the price held until the settlement at the new price ([`DecreaseDate::UntilSettled`]).
#[derive(Debug, Clone)]
struct Held {
    recorder: Id,
    key: CoverKey,
    events: Vec<Event>,
    /// The decrease (with VAT, positive).
    gross: Amount,
    /// The shipments of the contract at the new price right after the decrease, less the later
    /// decreases: the payments that reach it settle the supply at the new price.
    threshold: Amount,
    /// The overpayment the decrease made (the seller's debt to the buyer) not refunded,
    /// credited or settled yet.
    owed: Amount,
}

/// Walks the timeline of one contract (events in moment order). A return marked `creditAsAdvance`
/// gives two steps of its document: the return lowers the cover (an adjustment), then the money it
/// freed is credited as an advance ([`EventKind::Offset`], a tax invoice on the advance). These are
/// two events of п. 192.1 and п. 187.1 «а» ПКУ that do not net out. A return whose money is credited
/// to another deal brings the movements of that money itself: they are the second step. For a buyer
/// who is not a VAT payer the payment only moves between the deals (п. 192.2 ПКУ), so they are a part
/// of the first step.
///
/// **A decrease of the price waiting for the settlement** ([`DecreaseDate::UntilSettled`]). The
/// adjustment is dated with the settlement at the new price (ЗІР 101.15 № 43723). The overpayment
/// the decrease makes is the seller's debt until it is refunded or credited; then comes the
/// adjustment. The decrease lowers the shipments at once, but the cover keeps the old value,
/// `max(0, S + H, P)` with `H` the held decreases, until both of these happen: the payments reach
/// the shipments at the new price of the moment of the decrease (the debt at the new price is paid
/// in full), and the overpayment the decrease made is refunded, credited or settled by a later
/// shipment. Then a step of the decrease's document, dated with the moment that settled it, lowers
/// the cover: the adjustment on that date. A partial payment gives nothing. There is one
/// adjustment, on the payment that completes the settlement: the last payment, a netting
/// ([`EventKind::Netting`]) or the refund of the overpayment («датою події, що остаточно погашає
/// зобов'язання за новою ціною (остання оплата, взаємозалік, повернення переплати тощо)»). If it is
/// never settled, there is no adjustment and the liabilities stay.
///
/// **A balance moved by a replacement of a party** ([`EventKind::Transfer`]) moves the cover
/// without a tax document. Its step keeps `before == after` and records the move in
/// [`Step::shift`]. Every later step reports the cover of the documents (the cover less the shifts
/// so far), so a debt taken over and paid needs no tax invoice of the new party, and an advance
/// taken over covers the shipments to it.
pub fn walk(events: Vec<Event>) -> Vec<Step> {
    let mut timeline = Timeline::default();
    for group in group_events(events) {
        timeline.add(group);
    }
    timeline.steps
}

/// The key of the first event: the invoice for payment ([`Event::invoice`]); `None` means by the
/// contract.
type CoverKey = Option<Id>;

/// What the documents of a contract shipped and paid at one rate under one key.
#[derive(Debug, Clone, Copy, Default)]
struct RateBalance {
    shipped: Amount,
    paid: Amount,
}

impl RateBalance {
    fn advance(self) -> Amount {
        (self.paid - self.shipped).max_of(Amount::ZERO)
    }
}

/// The balances of a contract by rate, which tell the rate of the advance in a payment that also
/// settles a debt ([`Step::advances`]).
#[derive(Default)]
struct RateBalances {
    of: BTreeMap<(CoverKey, &'static str), RateBalance>,
    /// An event without a rate of its own (a netting, a balance taken over, the money of a payment
    /// agent) moved the contract: its advance by rate is not known.
    unknown: bool,
}

impl RateBalances {
    /// Adds the events of a document and returns the change of the advance by rate, if they are
    /// payments.
    fn add(&mut self, events: &[Event]) -> Vec<(&'static str, Amount)> {
        let mut changes: BTreeMap<&'static str, Amount> = BTreeMap::new();
        for e in events {
            let balance = self.of.entry((e.invoice, e.rate)).or_default();
            let before = balance.advance();
            match e.kind {
                EventKind::Shipment | EventKind::Return => balance.shipped += e.gross,
                EventKind::Payment => balance.paid += e.gross,
                EventKind::Offset
                | EventKind::Netting
                | EventKind::NettingAdvance
                | EventKind::Transfer
                | EventKind::Held
                | EventKind::Credit => self.unknown = true,
            }
            *changes.entry(e.rate).or_default() += balance.advance() - before;
        }
        if self.unknown || events.iter().any(|e| e.kind != EventKind::Payment) {
            return Vec::new();
        }
        changes.retain(|_, change| !change.is_zero());
        changes.into_iter().collect()
    }
}

/// The state of a contract after the documents walked so far.
#[derive(Default)]
struct Timeline {
    /// The cover of every first-event key of the contract. Every event moves the cover of its own
    /// key.
    covers: BTreeMap<CoverKey, Cover>,
    /// The cover the balances taken over by a replacement of a party brought ([`Step::shift`]).
    shifted: Amount,
    held: Vec<Held>,
    rates: RateBalances,
    steps: Vec<Step>,
}

impl Timeline {
    fn add(&mut self, group: Group) {
        let before = self.cover();
        let advances = self.rates.add(&group.events);
        let mut offsets: Vec<Event> = Vec::new();
        let (credited, own): (Vec<Event>, Vec<Event>) = group
            .events
            .into_iter()
            .partition(|e| e.kind == EventKind::Offset && !e.refund_first);
        let group = Group {
            events: own,
            ..group
        };
        for e in &group.events {
            offsets.extend(self.apply(e));
        }
        self.settle_held_debts();
        let after = self.cover();

        // A replacement of a party moves the cover without a tax document: the cover the documents
        // make is the cover less what the balances taken over brought.
        let shift = if group.events.iter().all(|e| e.kind == EventKind::Transfer) {
            after - before
        } else {
            Amount::ZERO
        };
        let (recorder, moment) = (group.recorder, group.moment);
        let (shipments, payments) = self.totals(&group.events);
        self.steps.push(Step {
            group,
            shipments,
            payments,
            before: before - self.shifted,
            after: after - self.shifted - shift,
            shift,
            released: false,
            advances,
        });
        self.shifted += shift;

        self.release_settled(moment);
        if offsets.is_empty() && credited.is_empty() {
            return;
        }
        let mut before = self.cover();
        for o in &offsets {
            self.cover_of(o).credit(o.gross);
        }
        // The money leaves the debt first: a decrease of the price that waited only for it is
        // settled here, and its adjustment comes before the advance that the money makes.
        let (paid, freed): (Vec<Event>, Vec<Event>) =
            credited.into_iter().partition(|c| c.gross.is_positive());
        for c in &freed {
            self.cover_of(c).pay(c.gross);
        }
        if !freed.is_empty() {
            self.settle_held_debts();
            let held = self.cover();
            self.release_settled(moment);
            before -= held - self.cover();
        }
        for c in paid {
            self.cover_of(&c).pay(c.gross);
            offsets.push(c);
        }
        let offset = Group {
            recorder,
            moment,
            events: offsets,
        };
        self.push_step(offset, before, false);
    }

    /// The cover of the contract: that of its keys, with the held decreases at the old price.
    fn cover(&self) -> Amount {
        self.covers
            .iter()
            .map(|(key, cover)| {
                let of_key = self.held.iter().filter(|h| h.key == *key);
                let held: Amount = of_key.map(|h| h.gross).sum();
                cover.value().max_of(cover.shipped + held)
            })
            .sum()
    }

    fn cover_of(&mut self, e: &Event) -> &mut Cover {
        self.covers.entry(e.invoice).or_default()
    }

    /// The shipments and the payments of the keys the events of a step moved, for its
    /// [`Step::basis`] (the side that raised the cover of its own key).
    fn totals(&self, events: &[Event]) -> (Amount, Amount) {
        let mut keys: Vec<CoverKey> = events.iter().map(|e| e.invoice).collect();
        keys.sort();
        keys.dedup();
        let covers = || keys.iter().filter_map(|k| self.covers.get(k));
        (
            covers().map(|c| c.shipped).sum(),
            covers().map(|c| c.paid).sum(),
        )
    }

    /// Adds a step that moves the cover from `before` to what it is now.
    fn push_step(&mut self, group: Group, before: Amount, released: bool) {
        let (shipments, payments) = self.totals(&group.events);
        self.steps.push(Step {
            group,
            shipments,
            payments,
            before: before - self.shifted,
            after: self.cover() - self.shifted,
            shift: Amount::ZERO,
            released,
            advances: Vec::new(),
        });
    }

    /// Moves the cover by an event. Returns the advance that the money of a return makes
    /// ([`EventKind::Offset`]).
    fn apply(&mut self, e: &Event) -> Option<Event> {
        let cover = self.cover_of(e);
        match e.kind {
            EventKind::Shipment => cover.ship(e.gross),
            EventKind::Payment => cover.pay(e.gross),
            EventKind::Return => return self.give_back(e),
            EventKind::Offset => cover.pay(e.gross),
            // A netting settles what was shipped and never more, so it is no first event of its
            // own.
            EventKind::Netting => {
                cover.settle(e.gross);
            }
            // What is above the unpaid shipments is the seller's debt, not a payment.
            EventKind::NettingAdvance => cover.settle_into_advance(e.gross),
            // A balance moved by a replacement of a party carries its first event along.
            EventKind::Transfer => cover.transfer(e.gross),
            // A payment agent first holds the money, then credits it.
            EventKind::Held => cover.hold(e.gross),
            EventKind::Credit => cover.credit(e.gross),
        }
        None
    }

    fn give_back(&mut self, e: &Event) -> Option<Event> {
        // A later decrease lowers the shipments the held decreases of its key wait for.
        for h in self.held.iter_mut().filter(|h| h.key == e.invoice) {
            h.threshold -= e.gross.abs();
        }
        let cover = self.cover_of(e);
        let freed = cover.give_back(e.gross, e.refund_first);
        let shipped = cover.shipped;
        if e.decrease_date == DecreaseDate::UntilSettled {
            self.hold(e, shipped, freed);
            return None;
        }
        if !e.credit_as_advance || !freed.is_positive() {
            return None;
        }
        Some(Event {
            kind: EventKind::Offset,
            gross: freed,
            vat: if freed == e.gross.abs() {
                e.vat.abs()
            } else {
                vat_of(freed, e.percent)
            },
            credit_as_advance: false,
            ..e.clone()
        })
    }

    /// Holds a decrease of the price until the payments reach `shipped`, the shipments at the new
    /// price, and `freed`, the overpayment it made, is settled.
    fn hold(&mut self, e: &Event, shipped: Amount, freed: Amount) {
        match self.held.iter_mut().find(|h| h.recorder == e.recorder) {
            Some(h) => {
                h.events.push(e.clone());
                h.gross += e.gross.abs();
                h.threshold = shipped;
                h.owed += freed;
            }
            None => self.held.push(Held {
                recorder: e.recorder,
                key: e.invoice,
                events: vec![e.clone()],
                gross: e.gross.abs(),
                threshold: shipped,
                owed: freed,
            }),
        }
    }

    /// The debt of the held decreases is what is left of the seller's debt of their key, the oldest
    /// first.
    fn settle_held_debts(&mut self) {
        for (key, cover) in &self.covers {
            let mut left = cover.owed;
            for h in self.held.iter_mut().filter(|h| h.key == *key) {
                h.owed = h.owed.min_of(left);
                left -= h.owed;
            }
        }
    }

    /// Gives a step to every held decrease that is settled at `moment`.
    fn release_settled(&mut self, moment: Moment) {
        while let Some(i) = self.held.iter().position(|h| self.is_settled(h)) {
            let before = self.cover();
            let h = self.held.remove(i);
            let group = Group {
                recorder: h.recorder,
                moment,
                events: h.events,
            };
            self.push_step(group, before, true);
        }
    }

    /// The payments reached the shipments at the new price, and nothing of the overpayment is owed.
    fn is_settled(&self, h: &Held) -> bool {
        // A key without a payment is not paid.
        let paid = match self.covers.get(&h.key) {
            Some(cover) => cover.paid,
            None => Amount::ZERO,
        };
        !h.owed.is_positive() && paid >= h.threshold
    }
}
