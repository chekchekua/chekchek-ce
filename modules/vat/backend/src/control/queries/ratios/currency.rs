//! A decrease of the first event under a contract in a foreign currency, at the rate of the tax
//! invoice. The return is booked at the rate of its own day, and its adjustment corrects the rows of
//! the tax invoice at their prices (п. 192.1 ПКУ, Порядок № 1307 п. 23), so the two amounts differ
//! by the change of the rate, and neither of them is wrong.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::vat::supply::SupplyTotalsView;

use super::OpenDecrease;
use crate::invoices::documents::generator::sale_of;
use crate::invoices::queries::first_event::{ContractKey, EventKind, Step};
use crate::model::codes::AdjustmentReason;

/// The amount of the adjustment that a return under a contract in a foreign currency calls for.
pub(super) struct AtInvoiceRate {
    pub gross: Amount,
    /// The rows of the adjustment are rounded each, so the sum may differ by a kopeck for every row
    /// of the return.
    pub rounding: Amount,
}

/// The decreases by returns of the contract `key`, by the index of their step: the return in the
/// currency × the rate of its sale. Empty for a contract in hryvnias.
pub(super) fn returns_at_invoice_rate(
    ctx: &ReadCtx<'_>,
    key: ContractKey,
    steps: &[Step],
) -> Result<Vec<Option<AtInvoiceRate>>> {
    let mut out: Vec<Option<AtInvoiceRate>> = steps.iter().map(|_| None).collect();
    let Some(contract) = key.contract else {
        return Ok(out);
    };
    if !steps.iter().any(returns_goods)
        || !module_sdk_ledger::fx::contract_is_foreign(ctx, &contract)?
    {
        return Ok(out);
    }
    for (i, step) in steps.iter().enumerate() {
        if returns_goods(step) {
            out[i] = at_invoice_rate(ctx, &steps[..=i], step)?;
        }
    }
    Ok(out)
}

/// The step returns goods. The adjustment of a lower price is for the amount booked
/// (`generator::adjustments::decrease`), so it does not count here.
fn returns_goods(step: &Step) -> bool {
    let priced = step.group.events.iter().any(|e| {
        e.kind == EventKind::Return && e.adjustment_reason == Some(AdjustmentReason::Price.code())
    });
    !priced && step.delta().is_negative() && gross_of(step, EventKind::Return).is_negative()
}

/// The events of `kind` of the step, with VAT.
fn gross_of(step: &Step, kind: EventKind) -> Amount {
    let events = step.group.events.iter();
    events.filter(|e| e.kind == kind).map(|e| e.gross).sum()
}

/// `None` when the sale of the return is not in the first event of the contract.
fn at_invoice_rate(
    ctx: &ReadCtx<'_>,
    earlier: &[Step],
    step: &Step,
) -> Result<Option<AtInvoiceRate>> {
    let doc = ctx.document(&step.group.recorder)?;
    // A return without its sale is one of the latest supply, as its adjustment is
    // (`generator::lookup::decrease_order`).
    let sale = sale_of(&doc)?;
    let supply = earlier.iter().rev().find(|s| {
        gross_of(s, EventKind::Shipment).is_positive()
            && sale.is_none_or(|sale| s.group.recorder == sale)
    });
    let Some(supply) = supply else {
        return Ok(None);
    };
    let sold = SupplyTotalsView::of(&ctx.document(&supply.group.recorder)?)?.total;
    let returned = SupplyTotalsView::of(&doc)?.total;
    let booked = gross_of(step, EventKind::Return).abs();
    if !sold.is_positive() || !returned.is_positive() || !booked.is_positive() {
        return Ok(None);
    }

    // At a higher rate the return of the whole supply takes the shipments below zero, and the step
    // stops at zero: all of it is returned.
    let decrease = if step.shipments.is_negative() {
        booked
    } else {
        -step.delta()
    };
    let at_supply = gross_of(supply, EventKind::Shipment).decimal() / sold.decimal();
    let at_return = booked.decimal() / returned.decimal();
    let rows: usize = doc.tables.values().map(Vec::len).sum();
    Ok(Some(AtInvoiceRate {
        gross: Amount::new(decrease.decimal() * at_supply / at_return),
        rounding: Amount::from_scaled(
            i64::try_from(rows).map_err(|e| Error::internal(e.to_string()))?,
        ),
    }))
}

impl OpenDecrease {
    /// The amount its adjustment is drawn up for.
    pub(super) fn adjustment(&self) -> (Amount, Amount) {
        match self.at_invoice_rate {
            Some(at_rate) => at_rate,
            None => (self.gross, Amount::ZERO),
        }
    }
}
