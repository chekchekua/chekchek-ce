//! The capabilities of documents: what a document of another module can do, without its code

// surface: Whether the document type is a money receipt or payment (`Cap::MONEY`)
pub use engine::caps::is_money_document;
// surface: What the «на підставі» base says about the deal a document settles (`Cap::Basis`)
pub use engine::caps::BasisDeal;
// surface: What a document type is in accounting terms
pub use engine::caps::Cap;
// surface: Why the party of an obligation changes (`Cap::PartyChange`)
pub use engine::caps::ChangeBasis;
// surface: The VAT side of a document type (`Cap::VatSide`)
pub use engine::caps::VatSide;

/// References that know what they point to
pub mod refs {
    // surface: the kind of a reference to a document with the capability AdvanceReport
    pub use engine::caps::refs::AdvanceReport;
    // surface: the kind of a reference to a document with the capability AssetDisposal
    pub use engine::caps::refs::AssetDisposal;
    // surface: the kind of a reference to a document with the capability AssetSalePaid
    pub use engine::caps::refs::AssetSalePaid;
    // surface: the kind of a reference to a document with the capability CashCount: the desk, the
    // surplus and the shortage of its count
    pub use engine::caps::refs::CashCount;
    // surface: the kind of a reference to a document with the capability ContractorAct
    pub use engine::caps::refs::ContractorAct;
    // surface: the kind of a reference to a document with the capability DividendsAccrual
    pub use engine::caps::refs::DividendsAccrual;
    // surface: the kind of a reference to a document with the capability GoodsSale
    pub use engine::caps::refs::GoodsSale;
    // surface: the kind of a reference to a document with the capability Hire, read as `HireView`
    pub use engine::caps::refs::HireDoc;
    // surface: the kind of a reference to a document with the capability MoneyPaymentBank
    pub use engine::caps::refs::MoneyPaymentBank;
    // surface: the kind of a reference to a document with the capability MoneyPaymentBankDeal
    pub use engine::caps::refs::MoneyPaymentBankDeal;
    // surface: the kind of a reference to a document with the capability MoneyPaymentCash
    pub use engine::caps::refs::MoneyPaymentCash;
    // surface: the kind of a reference to a document with the capability MoneyPaymentCashDeal
    pub use engine::caps::refs::MoneyPaymentCashDeal;
    // surface: the kind of a reference to a document with the capability MoneyReceiptBank
    pub use engine::caps::refs::MoneyReceiptBank;
    // surface: the kind of a reference to a document with the capability MoneyReceiptCash
    pub use engine::caps::refs::MoneyReceiptCash;
    // surface: the kind of a reference to a document with the capability NaturalLossNorm
    pub use engine::caps::refs::NaturalLossNorm;
    // surface: the kind of a reference to a document with the capability StoreReceipt
    pub use engine::caps::refs::StoreReceipt;
    // surface: the kind of a reference to a document with the capability SupplierTaxInvoice
    pub use engine::caps::refs::SupplierTaxInvoice;
    // surface: the kind of a reference to a document with the capability SupplyCustomerPaid
    pub use engine::caps::refs::SupplyCustomerPaid;
    // surface: the kind of a reference to a document with the capability SupplyPriceChangeCustomer
    pub use engine::caps::refs::SupplyPriceChangeCustomer;
    // surface: the kind of a reference to a document with the capability
    // SupplyPriceChangeSupplierDeal
    pub use engine::caps::refs::SupplyPriceChangeSupplierDeal;
    // surface: the kind of a reference to a document with the capability SupplyReturnCustomer
    pub use engine::caps::refs::SupplyReturnCustomer;
    // surface: the kind of a reference to a document with the capability SupplyReturnCustomerPaid
    pub use engine::caps::refs::SupplyReturnCustomerPaid;
    // surface: the kind of a reference to a document with the capability SupplyReturnSupplierDeal
    pub use engine::caps::refs::SupplyReturnSupplierDeal;
    // surface: the kind of a reference to a document with the capability SupplyReturnSupplierPaid
    pub use engine::caps::refs::SupplyReturnSupplierPaid;
    // surface: the kind of a reference to a document with the capability SupplySupplier
    pub use engine::caps::refs::SupplySupplier;
    // surface: the kind of a reference to a document with the capability SupplySupplierDeal
    pub use engine::caps::refs::SupplySupplierDeal;
    // surface: the kind of a reference to a document with the capability SupplySupplierPaid
    pub use engine::caps::refs::SupplySupplierPaid;
    // surface: the kind of a reference to a document with the capability VatFirstEventCustomer
    pub use engine::caps::refs::VatFirstEventCustomer;
    // surface: the kind of a reference to a document with the capability VatFirstEventSupplierDeal
    pub use engine::caps::refs::VatFirstEventSupplierDeal;
    // surface: the kind of a reference to a document with the capability VatInputDeal
    pub use engine::caps::refs::VatInputDeal;
}
