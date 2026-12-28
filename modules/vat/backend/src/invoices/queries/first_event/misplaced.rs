//! Returns of goods recorded on a deal that shipped nothing.
//!
//! A supply takes the advance it reaches and is recorded on the deal of that advance
//! (`module_sdk_ledger::vat::cover::KeyedCover::ship`), and a return follows it there. Earlier
//! versions recorded the return on the invoice of its own document. When the payment and the supply
//! named different deals, such a return lowers no first event, so nothing asks for the adjustment
//! of п. 192.1 ПКУ. The events of a posted document do not change by themselves; the control names
//! the return instead.

use std::collections::BTreeMap;

use module_sdk_ledger::prelude::*;

use super::{Event, EventKind, vat_of, walk};

/// The returns of a contract whose supply is recorded on another deal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MisplacedReturns {
    /// The documents of the returns, in their order.
    pub documents: Vec<Id>,
    /// The decrease of the first event that the returns would make with their supplies (gross).
    pub decrease: Amount,
}

/// Finds the returns recorded on a deal that shipped less than they return while another deal they
/// reach shipped more. `None` when every return stands with its supply, or when the first event
/// would not fall more with them moved (the money of a buyer who is not a VAT payer has not been
/// refunded, п. 192.2 ПКУ).
pub fn misplaced_returns(events: &[Event]) -> Option<MisplacedReturns> {
    let (moved, documents) = with_their_supplies(events);
    if documents.is_empty() {
        return None;
    }
    let decrease = falls(moved) - falls(events.to_vec());
    decrease.is_positive().then_some(MisplacedReturns {
        documents,
        decrease,
    })
}

/// The events with every return on the deals its supply is recorded on, and the documents moved.
fn with_their_supplies(events: &[Event]) -> (Vec<Event>, Vec<Id>) {
    let mut shipped: BTreeMap<Option<Id>, Amount> = BTreeMap::new();
    let mut out = Vec::with_capacity(events.len());
    let mut documents: Vec<Id> = Vec::new();
    for e in events {
        if e.kind != EventKind::Return {
            if matches!(e.kind, EventKind::Shipment | EventKind::Transfer) {
                *shipped.entry(e.invoice).or_default() += e.gross;
            }
            out.push(e.clone());
            continue;
        }

        let mut rest = e.gross.abs();
        for key in reached(e.invoice, &shipped) {
            let left = shipped.entry(key).or_default();
            let part = left.max_of(Amount::ZERO).min_of(rest);
            if !part.is_positive() {
                continue;
            }
            *left -= part;
            rest -= part;
            out.push(part_of(e, key, part));
            if key != e.invoice && !documents.contains(&e.recorder) {
                documents.push(e.recorder);
            }
        }
        if rest.is_positive() {
            *shipped.entry(e.invoice).or_default() -= rest;
            out.push(part_of(e, e.invoice, rest));
        }
    }
    (out, documents)
}

/// The deals a return of `own` reaches, in order: its own; the one without an invoice; every deal
/// of the contract when the return names no invoice.
fn reached(own: Option<Id>, shipped: &BTreeMap<Option<Id>, Amount>) -> Vec<Option<Id>> {
    let mut keys = vec![own];
    match own {
        Some(_) => keys.push(None),
        None => keys.extend(shipped.keys().filter(|k| k.is_some())),
    }
    keys
}

/// The part `gross` of the return `e` on the deal `invoice`.
fn part_of(e: &Event, invoice: Option<Id>, gross: Amount) -> Event {
    let vat = if gross == e.gross.abs() {
        e.vat
    } else {
        -vat_of(gross, e.percent)
    };
    Event {
        gross: -gross,
        vat,
        invoice,
        ..e.clone()
    }
}

/// The decreases of the first event over the timeline (each needs an adjustment).
fn falls(events: Vec<Event>) -> Amount {
    walk(events)
        .iter()
        .map(|s| (-s.delta()).max_of(Amount::ZERO))
        .sum()
}

#[cfg(test)]
mod tests {
    use module_sdk_ledger::testing::{amount, date};
    use pretty_assertions::assert_eq;

    use super::super::DecreaseDate;
    use super::*;

    const X: Id = Id::from_u128(70);

    fn ev(seq: i64, kind: EventKind, gross: &str, invoice: Option<Id>) -> Event {
        let percent = module_sdk_ledger::testing::vat_rates_on(date("2026-03-01")).percent_of("20");
        let gross = amount(gross);
        Event {
            recorder: Id::from_u128(seq.unsigned_abs().into()),
            moment: Moment::new(date("2026-03-01"), seq),
            kind,
            gross,
            vat: vat_of(gross, percent),
            rate: "20",
            percent,
            sale_date: None,
            adjusts: None,
            adjustment_reason: None,
            credit_as_advance: false,
            refund_first: false,
            decrease_date: DecreaseDate::Own,
            invoice,
        }
    }

    /// Paid 12 000,00 without an invoice, shipped by invoice X on the deal of the advance,
    /// returned 2 400,00 on X.
    fn on_another_deal() -> Vec<Event> {
        vec![
            ev(1, EventKind::Payment, "12000", None),
            ev(2, EventKind::Shipment, "12000", None),
            ev(3, EventKind::Return, "-2400", Some(X)),
        ]
    }

    #[test]
    fn a_return_on_a_deal_that_shipped_nothing_is_found() {
        assert_eq!(
            misplaced_returns(&on_another_deal()),
            Some(MisplacedReturns {
                documents: vec![Id::from_u128(3)],
                decrease: amount("2400"),
            })
        );
    }

    #[test]
    fn a_return_beside_its_supply_is_not() {
        for deal in [None, Some(X)] {
            let mut events = on_another_deal();
            for e in &mut events {
                e.invoice = deal;
            }
            assert_eq!(misplaced_returns(&events), None);
        }
    }

    /// The liabilities of a buyer who is not a VAT payer fall with the refund (п. 192.2 ПКУ).
    #[test]
    fn a_return_of_a_non_payer_without_a_refund_is_not() {
        let mut events = on_another_deal();
        for e in &mut events {
            e.refund_first = e.kind == EventKind::Return;
        }
        assert_eq!(misplaced_returns(&events), None);
    }

    /// The supply is on another invoice, which the return does not reach.
    #[test]
    fn a_return_of_another_invoice_is_not() {
        let mut events = on_another_deal();
        for e in &mut events[..2] {
            e.invoice = Some(Id::from_u128(71));
        }
        assert_eq!(misplaced_returns(&events), None);
    }
}
