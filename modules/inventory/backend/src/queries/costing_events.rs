//! The events of a key of any valued register in processing order
//! ([`crate::domain::costing::Event`]): the key's stored movements and costing requests, read by
//! the core's valuation storage (`module_sdk_ledger::stock::store`) and classified for the
//! algorithm as receipts and expenses from other sources, transfer receipts the calculator derived
//! itself, and requests. There is no SQL here.

use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::store::KeyMovement;
use module_sdk_ledger::stock::{store, store::Layouts};
use module_sdk_ledger::typed::AnyDocRef;

use module_sdk_ledger::stock::{COVER_OF, COVER_TO, COVER_UNITS, PROVISIONAL};

use crate::domain::costing::{
    ADJUSTS_RECORDER, CoverUnits, Event, EventKind, RETURN_OF, REVALUE_MARK, SOURCE, StockKey, Tag,
    lot_attrs,
};

/// Events of a key with `lower <= moment < upper` (both optional), excluding the movements and
/// requests of `exclude` (a document being edited), in processing order.
pub fn load_events(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    layouts: &Layouts,
    org: &Id,
    key: &StockKey,
    lower: Option<Moment>,
    upper: Option<Moment>,
    exclude: Option<&AnyDocRef>,
) -> Result<Vec<Event>> {
    let movements = store::key_movements(ctx, layouts, org, key, lower, upper, exclude.copied())?;
    let mut events = Vec::with_capacity(movements.len());
    for m in &movements {
        events.extend(movement_event(m)?);
    }
    // saturate: no upper bound: up to the open end of the books
    let hi = upper.unwrap_or(Moment::end_of(dates::OPEN_END));
    for r in store::key_requests(ctx, org, key, lower)? {
        if r.moment >= hi || exclude.is_some_and(|d| d.id() == r.recorder_id) {
            continue;
        }
        events.push(Event {
            moment: r.moment,
            recorder: r.recorder_id,
            phase: 1,
            line: r.request.line_no,
            sub: 1,
            origin: None,
            id: r.id,
            kind: EventKind::Request(Box::new(r)),
        });
    }
    events.sort_by_key(Event::sort_key);
    Ok(events)
}

/// The event of a stored movement; `None` for the results of the key's own requests (an issue, a
/// revaluation, a customer return valued at the cost of its sale, a correction of the cost of an
/// issue).
fn movement_event(m: &KeyMovement) -> Result<Option<Event>> {
    if m.written_by != SOURCE {
        return direct_event(m).map(Some);
    }
    if let Some(cover) = m.attr(COVER_TO) {
        return correction_event(m, cover).map(Some);
    }
    let own = [REVALUE_MARK, RETURN_OF, COVER_OF];
    if m.sign < 0 || own.iter().any(|mark| m.attr(mark).is_some()) {
        return Ok(None);
    }
    transfer_event(m).map(Some)
}

/// The event of `m` at its own position in its document.
fn event_of(m: &KeyMovement, phase: u8, kind: EventKind) -> Event {
    Event {
        moment: m.moment,
        recorder: m.recorder,
        phase,
        line: m.line,
        sub: 0,
        origin: None,
        id: m.id,
        kind,
    }
}

/// A movement that corrects the cost of provisional units this key received from a key whose
/// shortage a receipt covered. It is an amount without quantity and comes after everything the
/// covering document does at its moment (sort key: moment, the covering document, phase 3), so the
/// costs of that document never depend on it.
fn correction_event(m: &KeyMovement, cover: &Value) -> Result<Event> {
    let by = cover
        .as_str()
        .map(Id::parse)
        .transpose()
        .map_err(|e| Error::internal(format!("«{COVER_TO}» руху {}: {e}", m.id)))?
        .ok_or_else(|| Error::internal(format!("«{COVER_TO}» руху {} — не документ", m.id)))?;
    // In the form of the present version, as the rows are compared (`rows::StoredRow`): what the
    // key passes on from it must not depend on the version that wrote it.
    let units = m
        .attr(COVER_UNITS)
        .cloned()
        .map(serde_json::from_value::<CoverUnits>)
        .transpose()
        .map_err(|e| Error::internal(format!("«{COVER_UNITS}» руху {}: {e}", m.id)))?
        .ok_or_else(|| Error::internal(format!("рух {} без «{COVER_UNITS}»", m.id)))?
        .normalized();
    let amount = if m.sign < 0 { -m.amount } else { m.amount };
    Ok(Event {
        recorder: by,
        // The corrections of one moment on the key in the order they cause one another, those of
        // one depth by the line that wrote them (`Event::sort_key`).
        line: i64::from(units.depth),
        origin: Some((m.recorder, m.line)),
        ..event_of(m, 3, EventKind::Correction { units, amount })
    })
}

/// A receipt the calculator derived from an issue of another key.
fn transfer_event(m: &KeyMovement) -> Result<Event> {
    let (since, writedown) = lot_attrs(m.attrs.as_ref()).map_err(|e| {
        Error::internal(format!(
            "рух {} регістру запасів: реквізити не читаються ({e})",
            m.id
        ))
    })?;
    // Reads the provisional units among the received ones; a receipt without the attribute carries
    // none.
    let tags: Vec<Tag> = match m.attr(PROVISIONAL) {
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|e| Error::internal(format!("«{PROVISIONAL}» руху {}: {e}", m.id)))?,
        None => Vec::new(),
    };
    let kind = EventKind::TransferIn {
        batch: m.batch.clone(),
        since,
        qty: m.qty,
        amount: m.amount,
        writedown,
        tags,
    };
    Ok(event_of(m, 1, kind))
}

/// A movement of another source. A batch cost adjustment of another document B
/// (`attrs.adjustsRecorder`, e.g. the production step correcting an output to the actual cost) is
/// applied right after the receipts of B, before anything issued after them: sort key (moment_B,
/// recorder_B, phase 0, line MAX).
fn direct_event(m: &KeyMovement) -> Result<Event> {
    if m.sign <= 0 {
        let issue = EventKind::Input {
            batch: m.batch.clone(),
            qty: -m.qty,
            amount: -m.amount,
        };
        return Ok(event_of(m, 2, issue));
    }
    let receipt = EventKind::Input {
        batch: m.batch.clone(),
        qty: m.qty,
        amount: m.amount,
    };
    let event = event_of(m, 0, receipt);
    let adjusted = module_sdk_ledger::stored_id(
        m.attr(ADJUSTS_RECORDER).and_then(Value::as_str),
        "документ, собівартість партій якого коригує рух запасів",
    )?;
    Ok(match adjusted {
        Some(document) => Event {
            recorder: document,
            line: i64::MAX,
            ..event
        },
        None => event,
    })
}

/// Whether the key has corrections of its issue costs at or after `from`. A pass starting at `from`
/// that keeps the earlier issues would leave these corrections as they are (`CostingRun::restart`).
pub fn has_cover_rows(
    tx: &mut DerivedTx<'_, '_>,
    layouts: &Layouts,
    org: &Id,
    key: &StockKey,
    from: Moment,
) -> Result<bool> {
    Ok(!store::cover_recorders_shared(tx, layouts, org, key, from)?.is_empty())
}
