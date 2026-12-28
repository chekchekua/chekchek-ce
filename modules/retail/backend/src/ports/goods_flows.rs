//! The provider of the port `module_sdk_ledger::ports::GoodsFlows`: the goods a shop took from a
//! warehouse or gave back to it. The shop's own sales and losses move no goods of a warehouse.

use module_sdk_ledger::ports::{GoodsFlow, GoodsFlows};
use module_sdk_ledger::prelude::*;

use crate::documents::codes::{RETAIL_TRANSFER_IN, RETAIL_TRANSFER_OUT};

/// [`GoodsFlows`] over the transfers of a shop.
pub struct ShopTransfers;

impl GoodsFlows for ShopTransfers {
    fn flow(&self, _: &dyn BoundedReads, doc: &Document) -> Result<Option<GoodsFlow>> {
        let transfer = [RETAIL_TRANSFER_IN, RETAIL_TRANSFER_OUT].contains(&doc.doc_type.as_str());
        Ok(transfer.then_some(GoodsFlow::OwnShop))
    }
}
