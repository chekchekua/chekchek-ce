//! The provider of the port `module_sdk_ledger::ports::GoodsFlows` for the documents of the
//! warehouse: a loss, a surplus, a transfer to a shop kept at cost, a free receipt or transfer; what is none
//! of them (an own use, a regrading, an assembly) is named, so the reader can show it.

use module_sdk_ledger::ports::{GoodsFlow, GoodsFlows};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, TypedRow};

use crate::documents::free_receipt::FreeReceipt;
use crate::documents::free_receipt_return::FreeReceiptReturn;
use crate::documents::free_transfer::FreeTransfer;
use crate::documents::free_transfer_return::FreeTransferReturn;
use crate::documents::kit_assembly::KitAssembly;
use crate::documents::kit_disassembly::KitDisassembly;
use crate::documents::regrading_offset::RegradingOffset;
use crate::documents::stock_surplus::StockSurplus;
use crate::documents::stock_transfer::StockTransfer;
use crate::documents::stock_writeoff::{StockWriteoff, StockWriteoffHeader, WriteoffReason};

/// [`GoodsFlows`] over the documents of the warehouse.
pub struct WarehouseFlows;

impl GoodsFlows for WarehouseFlows {
    fn flow(&self, _: &dyn BoundedReads, doc: &Document) -> Result<Option<GoodsFlow>> {
        let other = |what: &str| GoodsFlow::Other { what: what.into() };
        Ok(Some(match doc.doc_type.as_str() {
            StockWriteoff::CODE => written_off(doc.header.read(StockWriteoffHeader::F.reason)?),
            // Between two warehouses the movements of an item cancel out.
            StockTransfer::CODE => GoodsFlow::OwnShop,
            FreeReceipt::CODE | FreeReceiptReturn::CODE => GoodsFlow::Bought,
            FreeTransfer::CODE | FreeTransferReturn::CODE => GoodsFlow::Sold,
            StockSurplus::CODE => GoodsFlow::Surplus,
            RegradingOffset::CODE => other("Пересортиця"),
            KitAssembly::CODE | KitDisassembly::CODE => {
                other("Комплектація або розукомплектування набору")
            }
            _ => return Ok(None),
        }))
    }
}

/// A loss in storage or in transit against a use of the goods by the organization.
fn written_off(reason: Option<WriteoffReason>) -> GoodsFlow {
    let Some(reason) = reason else {
        return GoodsFlow::Other {
            what: "Списання без причини".into(),
        };
    };
    match reason {
        WriteoffReason::Shortage
        | WriteoffReason::Spoilage
        | WriteoffReason::NaturalLoss
        | WriteoffReason::MartialDestruction => GoodsFlow::Lost {
            circumstances: reason.label().into(),
        },
        WriteoffReason::Admin
        | WriteoffReason::Selling
        | WriteoffReason::Production
        | WriteoffReason::Overhead
        | WriteoffReason::WarrantyRepair
        | WriteoffReason::Capital
        | WriteoffReason::DefenseTransfer => GoodsFlow::Other {
            what: reason.label().into(),
        },
    }
}
