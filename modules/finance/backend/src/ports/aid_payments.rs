//! `module_sdk_ledger::ports::AidPayments` by the contracts and their entries: the payments under
//! the contracts of loans and aid given without interest (пп. 14.1.257 ПКУ: the contract «не
//! передбачає нарахування процентів»).

use module_sdk_ledger::kinds::Contract;
use module_sdk_ledger::ports::{AidGiven, AidPayments};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;

use crate::model::at::At;
use crate::model::contract::{self, FinContract};
use crate::model::fin_kind::FinKind;
use crate::queries::balances;
use crate::queries::dividends::MONEY;
use crate::registers::DebtPart;

/// The provider of the port.
pub struct FinancialAid;

/// Whether the contract gives returnable financial aid: money given without interest, whatever the
/// contract is called.
fn is_aid(c: &FinContract) -> bool {
    matches!(c.kind, FinKind::AidIssued | FinKind::LoanIssued) && c.terms.rate.is_zero()
}

/// The contract of the debit side of an entry, by the chart; `None` for an account without contracts.
fn debit_contract(chart: &Chart, g: &GlEntry) -> Result<Option<Id>> {
    let slot = chart
        .get(&g.dr)
        .and_then(|a| a.subconto_index(Contract::CODE));
    match slot {
        Some(slot) => module_sdk_ledger::stored_id(g.dr_sub[slot].as_deref(), "Договір"),
        None => Ok(None),
    }
}

/// Whether the entry gives money under the contract `c`: Дт its debt, Кт money.
fn gives(chart: &Chart, g: &GlEntry, c: &FinContract) -> bool {
    let contract = c.id.to_string();
    MONEY.iter().any(|m| chart.is_under(&g.cr, m))
        && g.dr_sub.iter().any(|s| s.as_deref() == Some(&contract))
}

impl AidPayments for FinancialAid {
    fn given(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        from: Date,
        to: Date,
        on: Date,
    ) -> Result<Vec<AidGiven>> {
        let chart = ctx.chart()?;
        let mut out = Vec::new();
        for c in contract::of_org(ctx, org)?.iter().filter(|c| is_aid(c)) {
            let mut issues: Vec<AidGiven> = Vec::new();
            for e in ctx.account_entries(org, &c.account(), from, on.max(to), None)? {
                if !gives(&chart, &e.entry, c) {
                    continue;
                }
                match issues.iter_mut().find(|a| a.payment == e.recorder_id) {
                    Some(same) => same.amount += e.entry.amount,
                    None => issues.push(aid(c, e.recorder_id, e.moment.date, e.entry.amount)),
                }
            }
            if issues.is_empty() {
                continue;
            }

            // A repayment settles the earliest payment first, so the balance is in the latest ones.
            let at = At::end_of(on);
            let mut left = balances::debt(ctx, c, DebtPart::Principal, at)?.book()
                + balances::debt(ctx, c, DebtPart::Overdue, at)?.book();
            issues.sort_by_key(|a| std::cmp::Reverse(a.date));
            for issue in &mut issues {
                issue.left = left.min_of(issue.amount).max_of(Amount::ZERO);
                left -= issue.left;
            }
            out.extend(issues.into_iter().filter(|a| a.date <= to));
        }
        out.sort_by_key(|a| a.date);
        Ok(out)
    }

    fn of_payment(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        payment: &Id,
    ) -> Result<Option<AidGiven>> {
        let chart = ctx.chart()?;
        let mut found: Option<AidGiven> = None;
        for e in ctx.recorder_entries(payment)? {
            let Some(id) = debit_contract(&chart, &e.entry)? else {
                continue;
            };
            let Some(c) = contract::load(ctx, &id)?.filter(is_aid) else {
                continue;
            };
            if !gives(&chart, &e.entry, &c) {
                continue;
            }

            match &mut found {
                Some(same) => {
                    same.amount += e.entry.amount;
                    same.left = same.amount;
                }
                None => found = Some(aid(&c, *payment, e.moment.date, e.entry.amount)),
            }
        }
        Ok(found)
    }
}

fn aid(c: &FinContract, payment: Id, date: Date, amount: Amount) -> AidGiven {
    AidGiven {
        payment,
        date,
        counterparty: c.counterparty,
        contract: c.id,
        amount,
        left: amount,
    }
}
