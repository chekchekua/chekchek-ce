//! What the first event adds to the events of the register: the rules of a return and of an export,
//! the held decreases of the price and the nettings ([`finish`]).

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::vat::VatRateHistory;
use module_sdk_ledger::vat::cover::{Netting, NettingKind, refund_first};

use super::{
    ContractKey, DecreaseDate, Direction, Event, EventKind, customs_date, export_gross, is_export,
    price_increase,
};
use crate::model::policy::{PriceDecreaseDate, VatPolicy};

/// The events of the first event by contract, in moment order.
type Events = BTreeMap<ContractKey, Vec<Event>>;

/// What [`load`](super::load) and [`load_of_key`](super::load_of_key) add to the events of the
/// register: the refund-first rule of a return to a non-payer, the dates of an export, the decrease
/// of the price held until the settlement, the nettings `nets` of the side, and an increase of the
/// price before the payments of its date.
pub(super) fn finish(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    direction: Direction,
    mut out: Events,
    nets: Vec<Netting>,
) -> Result<Events> {
    if direction == Direction::Out {
        set_refund_first(ctx, &mut out)?;
        value_exports(ctx, &mut out)?;
        hold_price_decreases(ctx, org, &mut out)?;
    }
    if !nets.is_empty() {
        add_nettings(ctx, direction, &mut out, nets)?;
    }
    if direction == Direction::Out {
        price_increase::before_payments(ctx, org, &mut out)?;
    }
    Ok(out)
}

/// п. 192.2 ПКУ: a return to a buyer who is not a VAT payer lowers the liabilities only with the
/// refund of the money.
fn set_refund_first(ctx: &dyn module_sdk_ledger::BoundedReads, out: &mut Events) -> Result<()> {
    let of_return = |e: &Event| matches!(e.kind, EventKind::Return | EventKind::Offset);
    for (key, events) in out {
        if !events.iter().any(of_return) {
            continue;
        }
        let card = match key.counterparty {
            Some(cp) => ctx.catalog_item_opt(&cp)?,
            None => None,
        };
        for e in events.iter_mut().filter(|e| of_return(e)) {
            e.refund_first = refund_first(card.as_ref().map(|c| &c.data), e.moment.date)?;
        }
    }
    Ok(())
}

/// The events of an export: no payments, and the shipments at the date and the rate of the customs
/// declaration (п. 187.1, 187.11 ПКУ).
fn value_exports(ctx: &dyn module_sdk_ledger::BoundedReads, out: &mut Events) -> Result<()> {
    for (key, events) in out {
        if !is_export(ctx, *key)? {
            continue;
        }
        events.retain(|e| !matches!(e.kind, EventKind::Payment | EventKind::Offset));
        let mut docs: BTreeMap<Id, Option<Document>> = BTreeMap::new();
        for e in events.iter_mut() {
            let doc = match docs.entry(e.recorder) {
                Entry::Occupied(read) => read.into_mut(),
                Entry::Vacant(unread) => unread.insert(ctx.document_opt(&e.recorder)?),
            };
            let Some(doc) = doc else {
                continue;
            };
            if e.kind == EventKind::Shipment {
                // There is one event per rate, and an export document carries one zero rate.
                e.gross = export_gross(ctx, *key, doc, e.gross)?;
            }
            let declared = customs_date(doc)?;
            if declared > e.moment.date {
                e.moment = Moment::new(declared, e.moment.seq);
            }
        }
        events.sort_by_key(|e| e.moment);
    }
    Ok(())
}

/// By the policy on the date of the decrease, a decrease of the price waits for the settlement at
/// the new price (not for an export: its payments are no first event and are left out of the
/// timeline).
fn hold_price_decreases(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    out: &mut Events,
) -> Result<()> {
    let mut settles_on: BTreeMap<Date, bool> = BTreeMap::new();
    for (key, events) in out {
        if !events.iter().any(decreases_price) || is_export(ctx, *key)? {
            continue;
        }
        for e in events.iter_mut().filter(|e| decreases_price(e)) {
            let date = e.moment.date;
            let until_settled = match settles_on.get(&date) {
                Some(known) => *known,
                None => {
                    let policy = VatPolicy::load(ctx, org, date)?;
                    let settles = policy.price_decrease_date == PriceDecreaseDate::Settlement;
                    settles_on.insert(date, settles);
                    settles
                }
            };
            if until_settled {
                e.decrease_date = DecreaseDate::UntilSettled;
            }
        }
    }
    Ok(())
}

/// The answer about the settlement is about the price; a decrease of the volume of services (`QTY`,
/// code 102) keeps its own date.
fn decreases_price(e: &Event) -> bool {
    e.kind == EventKind::Return
        && e.adjustment_reason == Some("PRICE")
        && !e.credit_as_advance
        && e.decrease_date == DecreaseDate::Own
}

/// The nettings of the side's debts settle the shipments of the cover. This holds for the supplier
/// side too: the money paid after a netting is an advance, the first event of the tax credit
/// (п. 198.2 ПКУ), and a netting that settles the debt at the new price completes the settlement.
/// It applies only where a payment is a first event (`module_sdk_ledger::vat::cover::nettings`),
/// not for an export (its payments are left out).
fn add_nettings(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    direction: Direction,
    out: &mut Events,
    nets: Vec<Netting>,
) -> Result<()> {
    let history = VatRateHistory::read(ctx)?;
    for n in nets {
        let key = ContractKey {
            counterparty: n.counterparty,
            contract: n.contract,
        };
        if direction == Direction::Out && is_export(ctx, key)? {
            continue;
        }
        // An offset carries no VAT; a transfer carries the VAT of the balance it takes over.
        let (kind, vat, events) = match n.kind {
            // A contract without events of the first event has nothing to settle.
            NettingKind::Offset => match out.get_mut(&key) {
                Some(events) => (EventKind::Netting, Amount::ZERO, events),
                None => continue,
            },
            // A netting advance is kept even before the first shipment: the shipment that takes it
            // is the first event of its whole amount.
            NettingKind::IntoAdvance => (
                EventKind::NettingAdvance,
                Amount::ZERO,
                out.entry(key).or_default(),
            ),
            // A contract that takes a balance over may have no event of its own yet.
            NettingKind::Transfer => (EventKind::Transfer, n.vat, out.entry(key).or_default()),
        };
        // The rate of either is the basic rate of its date.
        let rates = history.on(n.moment.date)?;
        let rate = rates.standard()?.code();
        events.push(Event {
            recorder: n.recorder,
            moment: n.moment,
            kind,
            gross: n.amount,
            vat,
            rate,
            percent: rates.percent_of(rate),
            sale_date: None,
            adjusts: None,
            adjustment_reason: None,
            credit_as_advance: false,
            refund_first: false,
            decrease_date: DecreaseDate::Own,
            invoice: n.invoice,
        });
    }
    for events in out.values_mut() {
        events.sort_by_key(|e| e.moment);
    }
    Ok(())
}
