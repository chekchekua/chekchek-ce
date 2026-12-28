//! The provider of the port `module_sdk_ledger::ports::ExemptGoods` for the goods at commission
//! agents. A transfer on commission is the supply of the committent (пп. «е» пп. 14.1.191, п. 189.4
//! ПКУ), so the goods are used in it, not in the report of the agent; its costing request moves the
//! goods to the agent and has no mark of the use.

use std::collections::BTreeSet;

use module_sdk_ledger::kernel::dates::{OPEN_START, next_day};
use module_sdk_ledger::kinds::{Contract, Item};
use module_sdk_ledger::ports::{ExemptGoods, ExemptGoodsUse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref, TableSet, TypedRow};
use module_sdk_ledger::vat::VatRate;
use module_sdk_ledger::vat::compensated::{UntaxedSupply, issued_parts};

use crate::documents::codes::ConsignmentTransfer;
use crate::documents::consignment_transfer::{
    ConsignmentTransferHeader, ConsignmentTransferTables,
};

/// [`ExemptGoods`] over the transfers on commission.
pub struct TransferredExemptGoods;

impl ExemptGoods for TransferredExemptGoods {
    fn items(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        from: Date,
        to: Date,
    ) -> Result<Vec<Ref<Item>>> {
        let supplied: BTreeSet<_> = supplies(ctx, org, from, to)?
            .into_iter()
            .map(|supply| supply.item)
            .collect();
        Ok(supplied.into_iter().collect())
    }

    fn uses(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        item: Ref<Item>,
        to: Date,
    ) -> Result<Vec<ExemptGoodsUse>> {
        let marks = UntaxedSupply::new(ctx)?;
        let rate = Some(VatRate::Exempt);
        let mut issued = None;
        let mut out = Vec::new();
        for supply in supplies(ctx, org, OPEN_START, to)? {
            if supply.item != item
                || marks
                    .mark(ctx, supply.day, rate, supply.contract, item, item)?
                    .is_none()
            {
                continue;
            }
            let issued = match &issued {
                Some(read) => read,
                None => {
                    let end = Moment::start_of(next_day(to));
                    issued.insert(issued_parts(ctx, org, item, end)?)
                }
            };
            if let Some(taken) = issued.get(&supply.transfer) {
                out.push(ExemptGoodsUse {
                    document: supply.transfer,
                    day: supply.day,
                    goods: taken.scaled(supply.qty),
                });
            }
        }
        Ok(out)
    }

    fn bought(
        &self,
        _: &dyn PostingReads,
        _: &Id,
        _: Ref<Item>,
        _: Date,
    ) -> Result<Vec<(Id, Qty)>> {
        // The goods come to an agent from a warehouse only.
        Ok(Vec::new())
    }
}

/// The exempt rows of one item in a transfer.
struct ExemptSupply {
    transfer: Id,
    day: Date,
    contract: Option<Ref<Contract>>,
    item: Ref<Item>,
    qty: Qty,
}

/// The exempt supplies of the posted transfers of the days `from` to `to`.
fn supplies(ctx: &dyn PostingReads, org: &Id, from: Date, to: Date) -> Result<Vec<ExemptSupply>> {
    let mut out: Vec<ExemptSupply> = Vec::new();
    for doc in ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![ConsignmentTransfer::CODE.into()]),
        from: Some(from),
        to: Some(to),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })? {
        let contract = doc.header.read(ConsignmentTransferHeader::F.contract)?;
        for row in ConsignmentTransferTables::read(&doc.tables)?.goods {
            if row.amounts.vat_rate != Some(VatRate::Exempt) {
                continue;
            }
            let item = row.goods.item;
            match out
                .iter_mut()
                .find(|s| s.transfer == doc.id && s.item == item)
            {
                Some(same) => same.qty += row.goods.qty,
                None => out.push(ExemptSupply {
                    transfer: doc.id,
                    day: doc.date,
                    contract,
                    item,
                    qty: row.goods.qty,
                }),
            }
        }
    }
    Ok(out)
}
