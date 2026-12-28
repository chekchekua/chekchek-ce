//! The objects of the counts the module keeps the acts of
//! (`module_sdk_ledger::ports::InventoryCounts`): the cash desks, the bank accounts, the
//! settlements with the counterparties and, without a production module, the unfinished services.

use module_sdk_ledger::acc;
use module_sdk_ledger::cash::{CashRecord, HolderKind};
use module_sdk_ledger::ports::{CountObject, CountRecord, InventoryCounts};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::RegisterRecord;

use crate::documents::count_common::posted_within;
use crate::documents::{SERVICE_WIP_COUNT, bank_count, cash_count, settlement_count};

/// [`InventoryCounts`] of the closing module.
struct ClosingCounts;

/// The desks and the bank accounts with money at the end of `at`.
fn money(ctx: &dyn PostingReads, org: &Id, at: Date) -> Result<Vec<CountObject>> {
    let f = CashRecord::F;
    let rows = ctx.balance(
        CashRecord::CODE,
        org,
        MomentBound::end_of_day(at),
        &DimFilter::new(),
        &[f.kind.name(), f.account.name(), f.currency.name()],
    )?;
    let mut out = Vec::new();
    for row in &rows {
        let money = CashRecord::from_reg_row(row)?;
        let Some(holder) = money.account() else {
            continue;
        };
        if money.amount().is_zero() && row.amount(f.cur_amount.name())?.is_zero() {
            continue;
        }
        out.push(match money.kind() {
            HolderKind::Cash => cash_count::object(holder.id()),
            HolderKind::Bank => bank_count::object(holder.id()),
        });
    }
    Ok(out)
}

/// The unfinished services on 23; nothing where the production module keeps the account.
fn services(ctx: &dyn PostingReads, org: &Id, at: Date) -> Result<Option<CountObject>> {
    if crate::closing::overhead_distributed_elsewhere(ctx, org, at)? {
        return Ok(None);
    }
    let left = ctx.account_net(
        org,
        &AccountQuery::new(acc::PRODUCTION.code()),
        MomentBound::end_of_day(at),
    )?;
    Ok((!left.is_zero()).then(CountObject::work_in_progress))
}

impl InventoryCounts for ClosingCounts {
    fn objects(&self, ctx: &dyn PostingReads, org: &Id, at: Date) -> Result<Vec<CountObject>> {
        let mut out = money(ctx, org, at)?;
        out.extend(settlement_count::objects(ctx, org, at)?);
        out.extend(services(ctx, org, at)?);
        Ok(out)
    }

    fn counts(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        from: Date,
        to: Date,
    ) -> Result<Vec<CountRecord>> {
        let mut out = cash_count::counts(ctx, org, from, to)?;
        out.extend(bank_count::counts(ctx, org, from, to)?);
        out.extend(settlement_count::counts(ctx, org, from, to)?);
        for doc in posted_within(ctx, org, SERVICE_WIP_COUNT, from, to)? {
            out.push(CountRecord::without_difference(
                doc.id,
                doc.date,
                vec![CountObject::work_in_progress()],
            ));
        }
        Ok(out)
    }
}

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn InventoryCounts>(ClosingCounts);
}
