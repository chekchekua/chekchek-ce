//! The provider of the port `module_sdk_ledger::ports::ExemptGoods` for the stores at sale prices:
//! their sales write goods off 282 with no costing request, so what an exempt sale took comes from
//! the replay of the store ([`StoreParts`]). The sales of a store at cost are costing requests with
//! the mark of the use, which the VAT module reads itself.

use std::collections::BTreeSet;

use module_sdk_ledger::kinds::{Contract, Item};
use module_sdk_ledger::ports::{ExemptGoods, ExemptGoodsUse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Ref, RegisterRecord, TypedRow};
use module_sdk_ledger::vat::VatRate;
use module_sdk_ledger::vat::compensated::UntaxedSupply;

use crate::documents::retail_sales_report::ZReportHeader;
use crate::documents::store_parts::StoreParts;
use crate::model::nonpayer::retail_contract;
use crate::registers::RetailSalesRecord;

/// [`ExemptGoods`] over the stores at sale prices.
pub struct StoreExemptGoods;

impl ExemptGoods for StoreExemptGoods {
    fn items(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        from: Date,
        to: Date,
    ) -> Result<Vec<Ref<Item>>> {
        let sales = ctx.movements(
            &MovementQuery::new(RetailSalesRecord::CODE, *org)
                .filter(DimFilter::new().dim(RetailSalesRecord::F.rate, &VatRate::Exempt))
                .after(MomentBound::start_of_day(from))
                .through(MomentBound::end_of_day(to)),
        )?;
        let mut items = BTreeSet::new();
        for m in sales.iter().filter(|m| m.sign > 0) {
            items.extend(RetailSalesRecord::from_reg_row(&m.row)?.item);
        }
        Ok(items.into_iter().collect())
    }

    fn uses(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        item: Ref<Item>,
        to: Date,
    ) -> Result<Vec<ExemptGoodsUse>> {
        let supply = UntaxedSupply::new(ctx)?;
        let rate = VatRate::Exempt;
        let mut out = Vec::new();
        for mut sold in StoreParts::through(ctx, *org, to).sold_untaxed(item)? {
            let Some(goods) = sold.taken.remove(&rate) else {
                continue;
            };
            let contract = contract_of(ctx, org, AnyDocRef(sold.report))?;
            if supply
                .mark(ctx, sold.day, Some(rate), contract, item, item)?
                .is_some()
            {
                out.push(ExemptGoodsUse {
                    document: sold.report,
                    day: sold.day,
                    goods,
                });
            }
        }
        Ok(out)
    }

    fn bought(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        item: Ref<Item>,
        to: Date,
    ) -> Result<Vec<(Id, Qty)>> {
        StoreParts::through(ctx, *org, to).purchases(item)
    }
}

/// The contract of the sales of a Z-report: its own, or «Роздріб» of the organization.
fn contract_of(
    ctx: &dyn PostingReads,
    org: &Id,
    report: AnyDocRef,
) -> Result<Option<Ref<Contract>>> {
    let own = match ctx.document_opt(&report.0)? {
        Some(doc) => doc.header.read(ZReportHeader::F.contract)?,
        None => None,
    };
    Ok(match own {
        Some(contract) => Some(contract),
        None => retail_contract(ctx, org)?.map(Ref::new),
    })
}
