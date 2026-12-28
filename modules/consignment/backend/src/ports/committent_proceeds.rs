//! The provider of the port `module_sdk_ledger::ports::CommittentProceeds`: we are the commission
//! agent, and the money of the buyers of a committent's goods is not our income (п. 292.4 ПКУ).

use module_sdk_ledger::ports::{BuyersMoney, CommissionDeal, CommittentProceeds};
use module_sdk_ledger::prelude::*;

use crate::queries::{buyers_money, committent_proceeds};
use crate::registers::committent_sales::COMMITTENT_SALES;

/// [`CommittentProceeds`] over «Продаж товарів комітента» and «Звіт комітентові».
pub struct GoodsOfCommittents;

impl CommittentProceeds for GoodsOfCommittents {
    fn sales_register(&self) -> &'static str {
        COMMITTENT_SALES
    }

    fn deals(&self, ctx: &dyn PostingReads, org: &Id) -> Result<Vec<CommissionDeal>> {
        committent_proceeds::deals(ctx, org)
    }

    fn buyers_money(&self, ctx: &dyn PostingReads, org: &Id) -> Result<BuyersMoney> {
        buyers_money::read(ctx, org)
    }
}
