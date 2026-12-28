//! The date of an adjustment against the change it is drawn up on.
//!
//! **Basis.** ПКУ п. 192.1 абз. 1: the liabilities are adjusted when the consideration changes after
//! the supply, goods come back or the supplier returns a prepayment, «на підставі розрахунку
//! коригування до податкової накладної, складеному в порядку, встановленому для податкових
//! накладних»; Порядок № 1307 п. 21: an adjustment is drawn up in the order of the tax invoices, so
//! its date is that of the change, as a tax invoice has the date of its first event (п. 201.7 ПКУ).
//!
//! * A return of the goods or of the money: before it there is nothing to adjust, so an earlier date
//!   is an error. When the goods and the money go back on different days, only a date before both is.
//! * A change of the price or of the volume has the date that the policy gives its decrease (the
//!   settlement at the new price or the agreement), so another date is a warning.
//! * A later date is a warning: the change is of the earlier day. An adjustment already registered
//!   in ЄРПН keeps the date it was registered with, and one posted already keeps its date.
//!
//! The correction of an error (п. 22) and an adjustment to a redundant tax invoice (п. 25) are dated
//! by the discovery and have no change of the consideration behind them.

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::posting::BoundedReads;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, TypedRow};

use super::{TaxAdjustmentHeader, is_redundant};
use crate::domain::dates::DATA_END;
use crate::invoices::documents::common::already_posted;
use crate::invoices::queries::first_event::{self, ContractKey, Direction, Event, EventKind, Step};
use crate::invoices::registers::erpn;
use crate::model::codes::{AdjustmentKind, AdjustmentReason};
use crate::model::rates::ua_date;
use crate::rules::VatNotice;

const H: <TaxAdjustmentHeader as FieldSet>::Ids = TaxAdjustmentHeader::F;

/// The field of the date of a document.
const DATE: &str = "date";

/// The change of the consideration that an adjustment is drawn up on.
struct Change {
    /// The date the first event changed: the date of the adjustment.
    on: Date,
    /// The first day an adjustment on it has a ground; `None` for a change of the price.
    not_before: Option<Date>,
}

/// The error of the date of `doc`: earlier than the return it is drawn up on.
pub(super) fn too_early(ctx: &dyn BoundedReads, doc: &Document) -> Result<Option<FieldError>> {
    let Some((change, source)) = change_of(ctx, doc)? else {
        return Ok(None);
    };
    let early = change.not_before.is_some_and(|day| doc.date < day);
    if !early || is_registered(ctx, doc)? || already_posted(ctx, doc)? {
        return Ok(None);
    }
    Ok(Some(FieldError::new(
        DATE,
        format!(
            "Розрахунок коригування датовано {}, а {source} — {}. До цього дня сума компенсації не змінилася, тож підстави для розрахунку коригування ще немає (п. 192.1 ПКУ). Поставте дату {}",
            ua_date(doc.date),
            ua_date(change.on),
            ua_date(change.on),
        ),
    )))
}

/// The warning that `doc` is dated by another day than the change it is drawn up on.
pub(super) fn warning(ctx: &dyn BoundedReads, doc: &Document) -> Result<Option<Notice>> {
    let Some((change, source)) = change_of(ctx, doc)? else {
        return Ok(None);
    };
    if doc.date == change.on {
        return Ok(None);
    }
    Ok(Some(Notice::on(
        VatNotice::AdjustmentDate,
        FieldError::new(
            DATE,
            format!(
                "Розрахунок коригування датовано {}, а суму компенсації змінено {} ({source}). Розрахунок коригування складають датою цієї зміни (п. 192.1 ПКУ, п. 21 Порядку № 1307): поставте {}. Якщо його вже зареєстровано в ЄРПН з іншою датою, залиште ту, що в ЄРПН",
                ua_date(doc.date),
                ua_date(change.on),
                ua_date(change.on),
            ),
        ),
    )))
}

fn is_registered(ctx: &dyn BoundedReads, doc: &Document) -> Result<bool> {
    Ok(erpn::submission(ctx, &doc.id)?.is_some_and(|s| s.registered_at.is_some()))
}

/// What an adjustment says it is drawn up on.
struct Ground {
    /// The increase of the consideration, not a decrease.
    grows: bool,
    /// The goods or the money went back; otherwise the price or the volume changed.
    returned: bool,
    /// The document of the change.
    source: Id,
}

/// The ground of `doc`; `None` when it is not drawn up on a change of the consideration.
fn ground_of(doc: &Document) -> Result<Option<Ground>> {
    let grows = match doc.header.read(H.kind)? {
        Some(AdjustmentKind::Decrease) => false,
        Some(AdjustmentKind::Increase) => true,
        Some(AdjustmentKind::NoChange | AdjustmentKind::Nomenclature) | None => return Ok(None),
    };
    let returned = match doc.header.read(H.reason)? {
        Some(AdjustmentReason::Return | AdjustmentReason::AdvanceRefund) => true,
        Some(AdjustmentReason::Price | AdjustmentReason::Qty) => false,
        Some(_) | None => return Ok(None),
    };
    if is_redundant(doc)? {
        return Ok(None);
    }
    let source = doc.header.read(H.source_document)?.map(|link| link.id());
    Ok(source.map(|source| Ground {
        grows,
        returned,
        source,
    }))
}

/// The change of the first event that the source document of `doc` makes, and that document for a
/// text; `None` when the adjustment is not drawn up on a change of the consideration.
fn change_of(ctx: &dyn BoundedReads, doc: &Document) -> Result<Option<(Change, String)>> {
    let Some(ground) = ground_of(doc)? else {
        return Ok(None);
    };
    let Some(source) = ctx.document_opt(&ground.source)? else {
        return Ok(None);
    };
    let key = ContractKey {
        counterparty: doc.header.read(H.counterparty)?.map(|r| r.id()),
        contract: doc.header.read(H.contract)?.map(|r| r.id()),
    };
    let through = MomentBound::end_of_day(DATA_END);
    let mut of_key = first_event::load_of_key(ctx, &doc.org, Direction::Out, through, key)?;
    let Some(events) = of_key.remove(&key) else {
        return Ok(None);
    };
    let steps = first_event::steps(ctx, events.clone())?;
    let Some(step) = step_of(steps, &ground) else {
        return Ok(None);
    };
    let on = step.group.moment.date;
    let not_before =
        (ground.returned && !ground.grows).then(|| other_half(&events, &step.group.events, on));
    let text = format!("{} від {}", source.number, ua_date(source.date));
    Ok(Some((Change { on, not_before }, text)))
}

/// The step in which the source of `ground` moves the first event its way.
fn step_of(steps: Vec<Step>, ground: &Ground) -> Option<Step> {
    steps.into_iter().find(|step| {
        let delta = step.delta();
        let moves = if ground.grows {
            delta.is_positive()
        } else {
            delta.is_negative()
        };
        moves && step.group.recorder == ground.source
    })
}

/// The first of the two halves of a return whose `own` half was on `on`: the money given back
/// before the goods came, or the goods taken back before the money was returned.
fn other_half(events: &[Event], own: &[Event], on: Date) -> Date {
    let of_goods = own.iter().any(|e| e.kind == EventKind::Return);
    let other = if of_goods {
        EventKind::Payment
    } else {
        EventKind::Return
    };
    // The nearest one: an older refund belongs to an older return.
    let nearest = events
        .iter()
        .filter(|e| e.kind == other && e.gross.is_negative() && e.moment.date < on)
        .map(|e| e.moment.date)
        .max();
    match nearest {
        Some(day) => day,
        None => on,
    }
}
