//! The marker types of the document types of the module: the code of a type is `X::CODE`, a
//! reference to a document of the type is `Ref<X>`.

use module_sdk_ledger::typed::Kind;

module_sdk_ledger::document_kind!(
    /// «Передача на комісію».
    pub ConsignmentTransfer = "consignment.transfer"
);
module_sdk_ledger::document_kind!(
    /// «Звіт комісіонера».
    pub ConsignmentReport = "consignment.report"
);
module_sdk_ledger::document_kind!(
    /// «Повернення від комісіонера».
    pub ConsignmentReturn = "consignment.return"
);
module_sdk_ledger::document_kind!(
    /// «Передача в переробку».
    pub ProcessingTransfer = "consignment.processing_transfer"
);
module_sdk_ledger::document_kind!(
    /// «Надходження з переробки».
    pub ProcessingReceipt = "consignment.processing_receipt"
);
module_sdk_ledger::document_kind!(
    /// «Повернення матеріалів з переробки».
    pub ProcessingReturn = "consignment.processing_return"
);
module_sdk_ledger::document_kind!(
    /// «Списання запасів у комісіонера (переробника)».
    pub AgentStockWriteoff = "consignment.agent_stock_writeoff"
);
module_sdk_ledger::document_kind!(
    /// «Прийняття сировини в переробку» (we are the processor).
    pub TollingReceipt = "consignment.tolling_receipt"
);
module_sdk_ledger::document_kind!(
    /// «Звіт переробника» (we are the processor).
    pub TollingReport = "consignment.tolling_report"
);
module_sdk_ledger::document_kind!(
    /// «Прийняття товарів на комісію» (we are the commission agent).
    pub GoodsReceipt = "consignment.goods_receipt"
);
module_sdk_ledger::document_kind!(
    /// «Продаж товарів комітента» (we are the commission agent).
    pub GoodsSale = "consignment.goods_sale"
);
module_sdk_ledger::document_kind!(
    /// «Звіт комітентові» (we are the commission agent).
    pub CommittentReport = "consignment.committent_report"
);
module_sdk_ledger::document_kind!(
    /// «Повернення товарів комітентові» (we are the commission agent).
    pub GoodsReturn = "consignment.goods_return"
);

/// Every document type of the module, in registration order.
pub const TYPES: &[&str] = &[
    ConsignmentTransfer::CODE,
    ConsignmentReport::CODE,
    ConsignmentReturn::CODE,
    ProcessingTransfer::CODE,
    ProcessingReceipt::CODE,
    ProcessingReturn::CODE,
    AgentStockWriteoff::CODE,
    TollingReceipt::CODE,
    TollingReport::CODE,
    GoodsReceipt::CODE,
    GoodsSale::CODE,
    CommittentReport::CODE,
    GoodsReturn::CODE,
];
