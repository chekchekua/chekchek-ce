//! What of the money of the buyers a commission agent has in its income
//! ([`crate::domain::agent_income`]), by the port of the goods of committents. Nothing for an
//! organization that sells no goods of others.

use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::ports::{
    AdvanceUse, BuyerAdvance, CommissionDeal, CommittentProceeds, ProceedsPart,
};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::AnyDocRef;

use crate::domain::agent_income::{
    self, Advance, AgentIncome, AgentPayments, Payment, Reported, Sold, Used, shares_of_fee,
};
use crate::model::changed_rules::AGENT_MONEY;
use crate::model::status::{Timeline, org_kind};

/// The income of `org` from the money of its buyers as an agent.
pub fn agent_income(ctx: &ReadCtx<'_>, org: &Id) -> Result<AgentIncome> {
    let Some(goods) = ctx.port::<dyn CommittentProceeds>() else {
        return Ok(AgentIncome::default());
    };
    let money = goods.buyers_money(ctx, org)?;
    let kept = former_rule_through(ctx, org)?;
    let mut sold = Vec::new();
    for deal in goods.deals(ctx, org)? {
        sold.extend(sold_of(&deal, kept));
    }
    let advances: Vec<Advance> = money
        .advances
        .iter()
        .filter(|a| a.payment.money)
        .map(|a| advance(a, kept))
        .collect();
    let used: Vec<Used> = money
        .uses
        .iter()
        .filter(|u| u.payment.money)
        .map(used)
        .collect();
    Ok(agent_income::agent_income(&sold, &advances, &used))
}

/// The money of committents in the payments and refunds of the days `(from, to)`, as the book of
/// income has it.
pub fn payments_of_period(
    ctx: &ReadCtx<'_>,
    org: &Id,
    t: &Timeline,
    (from, to): (Date, Date),
) -> Result<AgentPayments> {
    let kind = org_kind(ctx, org)?;
    let kept = former_rule_through(ctx, org)?;
    let mut out = AgentPayments::default();
    for (payment, (at, money)) in agent_income(ctx, org)?.committents {
        let day = at.date;
        let booked = from <= day
            && day <= to
            && kept.is_none_or(|last| day > last)
            && t.on(day).is_some_and(|s| s.value().commission_income(kind));
        if booked {
            out.insert(payment, money);
        }
    }
    Ok(out)
}

/// The last day whose payments are in the income whole: a database of an earlier release, its
/// periods closed or declared before the update ([`AGENT_MONEY`]).
pub fn former_rule_through(ctx: &ReadCtx<'_>, org: &Id) -> Result<Option<Date>> {
    module_sdk_ledger::rule_start::fixed_through(ctx, org, &AGENT_MONEY)
}

/// Whether the receipt is the fee that a committent pays by a payment of its own (п. 292.4, 292.6
/// ПКУ: the income of the day it came).
pub fn is_fee_of_committent(ctx: &ReadCtx<'_>, org: &Id, receipt: AnyDocRef) -> Result<bool> {
    let Some(goods) = ctx.port::<dyn CommittentProceeds>() else {
        return Ok(false);
    };
    Ok(goods.deals(ctx, org)?.iter().any(|deal| {
        let paid_apart = !deal.fee_withheld || deal.reports.iter().any(|r| !r.withheld);
        paid_apart && deal.received.iter().any(|m| m.document == receipt.id())
    }))
}

/// The parts of the payments that pay for the goods of a contract of commission, with the fees by
/// the contract and by the reports. A payment of goods sold by the last day of the former rule
/// (`kept`) is in the income whole: a report changes no fee in it.
fn sold_of(deal: &CommissionDeal, kept: Option<Date>) -> Vec<Sold> {
    let mut parts: Vec<&ProceedsPart> = deal.proceeds.iter().collect();
    parts.sort_by_key(|p| (p.matched, p.document));

    let mut by_report: Vec<Option<Reported>> = vec![None; parts.len()];
    for report in &deal.reports {
        let of_report: Vec<usize> = (0..parts.len())
            .filter(|at| parts[*at].report == Some(report.document))
            .collect();
        let amounts: Vec<Amount> = of_report.iter().map(|at| parts[*at].amount).collect();
        // A report whose fee the committent pays apart takes nothing out of the proceeds.
        let fee = if report.withheld {
            report.fee
        } else {
            Amount::ZERO
        };
        for (at, fee) in of_report
            .into_iter()
            .zip(shares_of_fee(report.proceeds, fee, &amounts))
        {
            by_report[at] = Some(Reported {
                report: report.document,
                at: report.moment,
                fee,
            });
        }
    }

    let mut out = Vec::new();
    for (part, reported) in parts.into_iter().zip(by_report) {
        // An offset is no income received in money.
        if !part.money {
            continue;
        }
        out.push(Sold {
            payment: Payment {
                document: part.document,
                buyer: part.buyer,
            },
            paid: part.moment,
            sale: part.sale,
            at: part.matched,
            amount: part.amount,
            fee: if deal.fee_withheld {
                part.amount.percent(deal.fee_percent, Rounding::Kopeck)
            } else {
                Amount::ZERO
            },
            reported: reported.filter(|_| kept.is_none_or(|last| part.matched.date > last)),
        });
    }
    out
}

/// An advance; one of a period closed or declared before the update is in the income whole.
fn advance(a: &BuyerAdvance, kept: Option<Date>) -> Advance {
    let day = a.payment.moment.date;
    let told = a
        .told
        .as_ref()
        .filter(|_| kept.is_none_or(|last| day > last));
    let (committents, fee) = match told {
        Some(told) => (told.committents, told.fee),
        None => (Amount::ZERO, Amount::ZERO),
    };
    Advance {
        payment: Payment {
            document: a.payment.document,
            buyer: a.payment.buyer,
        },
        paid: a.payment.moment,
        amount: a.payment.amount,
        told: committents,
        fee,
    }
}

fn used(u: &AdvanceUse) -> Used {
    Used {
        payment: Payment {
            document: u.payment.document,
            buyer: u.payment.buyer,
        },
        paid: u.payment.moment,
        by: u.used_by,
        at: u.used,
        amount: u.payment.amount,
        own_sale: u.own_sale,
    }
}
