//! The kinds of a typed reference (`Ref<Counterparty>`): the catalogs of the core and the
//! capabilities

// surface: the kind of a reference to the catalog or document BankAccount
pub use engine::kinds::BankAccount;
// surface: the kind of a reference to the catalog or document CashDesk
pub use engine::kinds::CashDesk;
// surface: the kind of a reference to the catalog or document CashFlowItem
pub use engine::kinds::CashFlowItem;
// surface: the kind of a reference to the catalog or document Contract
pub use engine::kinds::Contract;
// surface: the kind of a reference to the catalog or document Counterparty
pub use engine::kinds::Counterparty;
// surface: the kind of a reference to the catalog or document CounterpartyBranch
pub use engine::kinds::CounterpartyBranch;
// surface: the kind of a reference to the catalog or document Currency
pub use engine::kinds::Currency;
// surface: the kind of a reference to the catalog or document Division
pub use engine::kinds::Division;
// surface: the kind of a reference to the catalog or document Employee
pub use engine::kinds::Employee;
// surface: the kind of a reference to the catalog or document ExpenseItem
pub use engine::kinds::ExpenseItem;
// surface: the kind of a reference to the catalog or document InvoiceForPayment
pub use engine::kinds::InvoiceForPayment;
// surface: the kind of a reference to the catalog or document InvoiceForPaymentPaid
pub use engine::kinds::InvoiceForPaymentPaid;
// surface: the kind of a reference to an invoice for payment from a supplier
pub use engine::kinds::SupplierInvoiceForPayment;
// surface: the kind of a supplier's invoice read as the base of a payment
pub use engine::kinds::SupplierInvoicePaid;
// surface: the kind of a reference to the catalog or document Item
pub use engine::kinds::Item;
// surface: the kind of a reference to the catalog or document Kved
pub use engine::kinds::Kved;
// surface: the kind of a reference to the catalog or document Organization
pub use engine::kinds::Organization;
// surface: the kind of a reference to the catalog or document Tax
pub use engine::kinds::Tax;
// surface: the kind of a reference to the catalog or document Warehouse
pub use engine::kinds::Warehouse;
