//! The provider of the port `module_sdk_ledger::ports::GoodsFlows`: goods handed over to a commission
//! agent for sale and taken back, and materials sent to a processor.

use module_sdk_ledger::ports::{GoodsFlow, GoodsFlows};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;

use crate::documents::codes::{
    ConsignmentReturn, ConsignmentTransfer, ProcessingReceipt, ProcessingReturn, ProcessingTransfer,
};

/// [`GoodsFlows`] over the documents of commission and of processing.
pub struct AgentFlows;

impl GoodsFlows for AgentFlows {
    fn flow(&self, _: &dyn BoundedReads, doc: &Document) -> Result<Option<GoodsFlow>> {
        Ok(match doc.doc_type.as_str() {
            ConsignmentTransfer::CODE | ConsignmentReturn::CODE => Some(GoodsFlow::Sold),
            ProcessingTransfer::CODE | ProcessingReceipt::CODE | ProcessingReturn::CODE => {
                Some(GoodsFlow::Other {
                    what: "Давальницька переробка".into(),
                })
            }
            _ => None,
        })
    }
}
