//! Графа 2 of a consolidated tax invoice for the goods used: the supplier's tax invoices of the
//! units that the source took from the stock.
//!
//! **Basis.** Порядок № 1307 п. 16 пп. 1 абз. 5: графа 2 holds «дати складання та порядкові номери
//! податкових накладних, складених на такого платника податку при постачанні йому
//! товарів/послуг … за якими він визначає податкові зобов'язання відповідно до пункту 198.5 …
//! та пункту 199.1», and for type 13 «також … опис (номенклатура)».
//!
//! Under FIFO they are the tax invoices of the batches written off. Under the weighted average cost
//! the stock keeps no batches (НП(С)БО 9 п. 18, 19) and the Порядок names no way to choose: the
//! base has the prices of all the goods on hand, so the invoices are those of the latest receipts
//! that make up the stock before the write-off; a receipt spent entirely is not among them. The
//! goods of one receipt may have several invoices, on the advance and on the rest.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::caps::Cap;
use module_sdk_ledger::core_catalogs::{ItemData, ItemKind};
use module_sdk_ledger::document::party::deal_party_id;
use module_sdk_ledger::ports::CompensatingTiming;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::vat::conditional::mark_of;

use super::special::invoice_reference;
use crate::domain::rows::sums_by_rate;
use crate::invoices::documents::contract_key;
use crate::invoices::documents::incoming_tax_invoice::{
    awaits, credit_right_date, drawn_on, entered_of, of_advance, registrations_of_contract,
};
use crate::invoices::documents::rows::ROWS;
use crate::invoices::queries::compensating::usage_of;
use crate::invoices::queries::first_event::{self, ContractKey, Direction, Event, EventKind};
use crate::invoices::queries::input_credit::schedule;
use crate::model::codes::CreditUsage;
use crate::model::policy::compensating_timing;
use crate::model::sources::is_purchase;

/// The goods from the stock whose use in `source` charges the liabilities of п. 198.5 ПКУ: those of
/// its costing requests with the mark of the conditional supply, but not the ones bought without VAT
/// or compensated at the purchase. Empty for a source that takes nothing from the stock.
pub(super) fn goods_of(ctx: &dyn PostingReads, source: &Document) -> Result<BTreeSet<Id>> {
    let mut out = BTreeSet::new();
    for r in ctx.recorder_costing_requests(&source.id)? {
        let Some(mark) = mark_of(&r.request)? else {
            continue;
        };
        let free: Qty = [mark.compensated, mark.without_vat]
            .into_iter()
            .flatten()
            .sum();
        let bought = mark
            .purchases
            .is_none_or(|p| p.iter().any(|(_, cost)| cost.is_positive()));
        if bought && free < r.request.qty {
            out.insert(r.request.item);
        }
    }
    Ok(out)
}

/// Whether `item` is an own product: it has no purchase invoice of its own.
pub(super) fn is_product(ctx: &dyn PostingReads, item: &Id) -> Result<bool> {
    let Some(card) = ctx.catalog_item_opt(item)? else {
        return Ok(false);
    };
    let kind = card.data.read(ItemData::F.kind)?;
    Ok(matches!(kind, Some(ItemKind::Product | ItemKind::Semi)))
}

/// The «дата № номер» of the supplier's tax invoices of the units of `item` that `source` took from
/// the stock and whose liabilities are charged in `period`, in date order, each once.
pub(super) fn references(
    ctx: &dyn PostingReads,
    source: &Document,
    item: &Id,
    period: Period,
) -> Result<Vec<String>> {
    let mut invoices: BTreeMap<(Date, Id), Document> = BTreeMap::new();
    for receipt in receipts_of(ctx, source, item)? {
        let Some(purchase) = ctx.document_opt(&receipt)? else {
            continue;
        };
        if !is_purchase(ctx.app(), &purchase.doc_type) {
            continue;
        }
        let entered = entered_of(ctx, &purchase)?;
        for d in entered.into_iter().chain(on_advances(ctx, &purchase)?) {
            if charges(ctx, &d, source, period)? {
                invoices.insert((drawn_on(&d)?, d.id), d);
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    for d in invoices.values() {
        if let Some(reference) = invoice_reference(d)?
            && !out.contains(&reference)
        {
            out.push(reference);
        }
    }
    Ok(out)
}

/// The receipts of the units of `item` that `source` took from the stock.
fn receipts_of(ctx: &dyn PostingReads, source: &Document, item: &Id) -> Result<BTreeSet<Id>> {
    let f = StockRecord::F;
    let mut batches = BTreeSet::new();
    let mut taken = false;
    for m in ctx.recorder_movements(&source.id)? {
        let own = m.register == StockRecord::CODE && m.sign < 0;
        if !own || m.row.dim_id(f.item.name())? != Some(*item) {
            continue;
        }
        taken = true;
        batches.extend(m.row.dim_id(f.batch.name())?);
    }
    if taken && batches.is_empty() {
        return latest_receipts(ctx, source, item);
    }
    Ok(batches)
}

/// The latest receipts of `item` that make up its stock in the organization before `source`. Goods
/// that a customer returned came from an earlier purchase, so their return covers nothing.
fn latest_receipts(ctx: &dyn PostingReads, source: &Document, item: &Id) -> Result<BTreeSet<Id>> {
    let f = StockRecord::F;
    let query = MovementQuery::new(StockRecord::CODE, source.org)
        .filter(DimFilter::new().eq(f.item.name(), item))
        .through(MomentBound::Before(source.moment()));
    let mut left = Qty::ZERO;
    let mut receipts: Vec<(Moment, Id, Qty)> = Vec::new();
    for m in ctx.movements(&query)? {
        let qty = m.row.qty(f.qty.name())?;
        if m.sign < 0 {
            left -= qty;
            continue;
        }
        left += qty;
        if qty.is_positive() && m.row.dim_id(f.batch.name())? == Some(m.recorder_id) {
            receipts.push((m.moment, m.recorder_id, qty));
        }
    }
    receipts.sort_by_key(|(moment, id, _)| std::cmp::Reverse((*moment, *id)));
    let mut out = BTreeSet::new();
    for (_, id, qty) in receipts {
        if !left.is_positive() {
            break;
        }
        let returned = match ctx.document_opt(&id)? {
            Some(d) => ctx
                .app()
                .document_has(&d.doc_type, Cap::SupplyReturn(Side::Customer)),
            None => false,
        };
        if !returned {
            out.insert(id);
            left -= qty;
        }
    }
    Ok(out)
}

/// The supplier's tax invoices on the advances that `purchase` settled (п. 201.7 ПКУ: an invoice is
/// drawn up on every part of a prepayment): those over the part of the advances of the contract
/// that this purchase took ([`settled_part`]).
fn on_advances(ctx: &dyn PostingReads, purchase: &Document) -> Result<Vec<Document>> {
    let key = ContractKey {
        counterparty: deal_party_id(ctx.app(), purchase)?,
        contract: contract_key(purchase)?.contract,
    };
    let through = MomentBound::end_of_day(purchase.date);
    let mut of_key = first_event::load_of_key(ctx, &purchase.org, Direction::In, through, key)?;
    let Some(events) = of_key.remove(&key) else {
        return Ok(Vec::new());
    };
    let (from, to) = settled_part(events, purchase.id);
    let mut out = Vec::new();
    if to <= from {
        return Ok(out);
    }
    let mut start = Amount::ZERO;
    for d in registrations_of_contract(ctx, &purchase.org, key, purchase.date)? {
        if !of_advance(ctx, &d)? {
            continue;
        }
        let end = start + schedule::gross_of(&sums_by_rate(d.rows(ROWS))?);
        if start < to && end > from {
            out.push(d);
        }
        start = end;
    }
    Ok(out)
}

/// The part of the advances of a contract that `purchase` took, as their running total before and
/// after it: the goods received take the advances in their order.
fn settled_part(events: Vec<Event>, purchase: Id) -> (Amount, Amount) {
    let (mut from, mut own) = (Amount::ZERO, Amount::ZERO);
    for step in first_event::walk(events).iter().filter(|s| !s.released) {
        let shipped = step.group.events.iter();
        let received: Amount = shipped
            .filter(|e| e.kind == EventKind::Shipment)
            .map(|e| e.gross)
            .sum();
        let settled = (received - step.delta().max_of(Amount::ZERO)).max_of(Amount::ZERO);
        if step.group.recorder == purchase {
            own += settled;
        } else if own.is_zero() {
            from += settled;
        }
    }
    (from, from + own)
}

/// Whether the credit of `invoice` is compensated in `period` by the liabilities of `source`: not
/// one compensated at the purchase (`creditUsage`), and, when the liabilities follow the right to
/// the credit, one whose right has arisen by the end of the period (for a source of an earlier
/// month, in the period itself).
fn charges(
    ctx: &dyn PostingReads,
    invoice: &Document,
    source: &Document,
    period: Period,
) -> Result<bool> {
    if let Some(CreditUsage::Exempt | CreditUsage::NonBusiness | CreditUsage::NotObject) =
        usage_of(invoice)?
    {
        return Ok(false);
    }
    let policy = ctx.policy(&source.org, source.date)?;
    Ok(match compensating_timing(&policy)? {
        CompensatingTiming::UseDate => true,
        CompensatingTiming::CreditRight => {
            let right = credit_right_date(invoice)?;
            !awaits(invoice)?
                && right <= period.last_day()
                && (source.date >= period.first_day() || right >= period.first_day())
        }
    })
}
