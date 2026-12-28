//! «Рахунок постачальника» as a structure: the header [`SupplierInvoiceHeader`], the tables
//! [`SupplierInvoiceTables`] and the totals of a trade document ([`TradeTotals`]).

use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::meta::FieldMeta;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{Side, main_contract};
use module_sdk_ledger::typed::{DocFields, DocTables, Ref};

use crate::documents::fields;
use crate::documents::model::{GoodsRow, PricesFields, ServiceRow, TradeTotals};

module_sdk_ledger::document_kind!(
    /// «Рахунок постачальника».
    pub SupplierInvoice = "trade.supplier_invoice"
);
module_sdk_ledger::typed_document!(SupplierInvoice => header = SupplierInvoiceHeader, tables = SupplierInvoiceTables, totals = TradeTotals);

/// The header of «Рахунок постачальника».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SupplierInvoiceHeader {
    /// The supplier who issued the invoice, filled from the contract while blank.
    #[field(
        key,
        label = "Постачальник",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.contract.name()),
        party(role = SUPPLIER, settles)
    )]
    pub counterparty: Ref<Counterparty>,
    #[field(
        key,
        label = "Договір",
        ctor = fields::deal_contract(Self::F.counterparty.name(), Side::Supplier),
        meta = main_contract::unsettled_field
    )]
    pub contract: Ref<Contract>,
    /// The number the supplier gave the invoice: the purpose of a payment names it, and the import
    /// of a bank statement finds the invoice by it.
    #[field(
        label = "Вхідний номер",
        meta = FieldMeta::searched,
        hint = "Номер з рахунку: його вказують у призначенні платежу, і за ним програма знаходить рахунок у банківській виписці"
    )]
    pub supplier_number: String,
    #[field(label = "Вхідна дата", hint = "Порожнє — дата документа")]
    pub supplier_date: Option<Date>,
    #[field(
        label = "Оплатити до",
        hint = "Порожнє — дата документа плюс строк оплати за договором"
    )]
    pub due_date: Option<Date>,
    #[field(flatten)]
    pub prices: PricesFields,
}

/// The tables of «Рахунок постачальника».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct SupplierInvoiceTables {
    #[table(label = "Товари")]
    pub goods: Vec<GoodsRow>,
    #[table(label = "Послуги")]
    pub services: Vec<ServiceRow>,
}
