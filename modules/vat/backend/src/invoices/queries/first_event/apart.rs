//! The first event document by document ([`steps`]): a Z-report with the sales of the day and the
//! returns of earlier sales makes two changes of the cover, not one of their difference. The sales
//! have the tax invoice of the day (п. 201.4 ПКУ, п. 14 Порядку № 1307), and the returns have
//! adjustments of the invoices of their sale days (п. 192.1). Whoever draws up, checks or counts
//! the tax documents of the steps reads them here; [`walk`] alone gives the difference.

use module_sdk_ledger::prelude::*;

use super::{Event, EventKind, Group, Step, walk};
use crate::model::sources::is_retail_report;

/// The steps of the timeline of a contract, with the sales and the returns of a Z-report apart.
pub fn steps(ctx: &dyn module_sdk_ledger::BoundedReads, events: Vec<Event>) -> Result<Vec<Step>> {
    let walked = walk(events);
    let mut out: Vec<Step> = Vec::with_capacity(walked.len());
    for step in walked {
        let Some((sale, returned)) = split(&step) else {
            out.push(step);
            continue;
        };
        let of_retail = ctx
            .document_opt(&step.group.recorder)?
            .is_some_and(|d| is_retail_report(ctx.app(), &d.doc_type));
        if of_retail {
            out.extend([sale, returned]);
        } else {
            out.push(step);
        }
    }
    Ok(out)
}

/// Splits a Z-report with the sales of the day and the returns of earlier days into two steps: the
/// sales raise the first event (a tax invoice of the day), and the returns lower it (adjustments of
/// the invoices of their sale days). Returns `None` if the report has only one side or its events
/// do not move the cover by «sales − returns».
fn split(step: &Step) -> Option<(Step, Step)> {
    let positive = |e: &Event| {
        (e.kind == EventKind::Shipment || e.kind == EventKind::Payment) && e.gross.is_positive()
    };
    let (sales, returns): (Vec<_>, Vec<_>) = step.group.events.iter().cloned().partition(positive);
    let sold: Amount = sales
        .iter()
        .filter(|e| e.kind == EventKind::Shipment)
        .map(|e| e.gross)
        .sum();
    let returned: Amount = returns
        .iter()
        .filter(|e| e.kind == EventKind::Return)
        .map(|e| -e.gross)
        .sum();
    if !sold.is_positive() || !returned.is_positive() || step.before + sold - returned != step.after
    {
        return None;
    }

    let mid = step.before + sold;
    let sale = Step {
        group: Group {
            recorder: step.group.recorder,
            moment: step.group.moment,
            events: sales,
        },
        shipments: step.shipments + returned,
        payments: step.payments + returned,
        before: step.before,
        after: mid,
        shift: Amount::ZERO,
        released: step.released,
        advances: Vec::new(),
    };

    let ret = Step {
        group: Group {
            recorder: step.group.recorder,
            moment: step.group.moment,
            events: returns,
        },
        shipments: step.shipments,
        payments: step.payments,
        before: mid,
        after: step.after,
        shift: Amount::ZERO,
        released: step.released,
        advances: Vec::new(),
    };
    Some((sale, ret))
}
