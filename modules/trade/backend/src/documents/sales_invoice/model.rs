//! «Реалізація товарів і послуг» as a structure: the header [`SalesInvoiceHeader`], the tables
//! [`SalesInvoiceTables`] and the totals of a trade document ([`TradeTotals`]). The metadata of the
//! form is generated from them.

use module_sdk_ledger::analytics::Analytics;
use module_sdk_ledger::kinds::{
    BankAccount, Contract, Counterparty, CounterpartyBranch, Warehouse,
};
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::{DocFields, DocTables, Ref};

use crate::documents::fields;
use crate::documents::model::{PricesFields, SaleGoodsRow, SaleServiceRow, TradeTotals};

module_sdk_ledger::document_kind!(
    /// «Реалізація товарів і послуг».
    pub SalesInvoice = "trade.sales_invoice"
);
module_sdk_ledger::typed_document!(SalesInvoice => header = SalesInvoiceHeader, tables = SalesInvoiceTables, totals = TradeTotals);

/// The header of «Реалізація товарів і послуг».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SalesInvoiceHeader {
    /// The buyer (the deal party), filled from the contract while blank.
    #[field(
        key,
        label = "Покупець",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.contract.name()),
        party(role = BUYER, settles)
    )]
    pub counterparty: Ref<Counterparty>,
    /// Of the buyer and the organization, of a sale kind.
    #[field(
        key,
        label = "Договір",
        ctor = fields::deal_contract(Self::F.counterparty.name(), Side::Customer),
        meta = module_sdk_ledger::settlements::main_contract::deal_field
    )]
    pub contract: Ref<Contract>,
    /// The branch of the buyer that is the party of the deal: the tax invoice names it (Порядок
    /// № 1307, п. 1, 7). The debt stays with the buyer.
    #[field(
        label = "Філія покупця",
        ctor = module_sdk_ledger::core_catalogs::deal_branch_ref(
            Self::F.counterparty.name(),
            Self::F.contract.name()
        ),
        hint = "Якщо товари чи послуги отримує філія покупця: її номер і назва йдуть у накладну й податкову накладну. Новий документ бере філію з договору"
    )]
    pub buyer_branch: Option<Ref<CounterpartyBranch>>,
    /// «Банківський рахунок організації»: the account the buyer pays to.
    #[field(
        label = "Банківський рахунок організації",
        meta = |_f| fields::org_bank_account_field()
    )]
    pub bank_account: Option<Ref<BankAccount>>,
    #[field(
        label = "Склад",
        meta = fields::sale_warehouse,
        hint = "Обов'язковий, якщо є товари. Типові склади вказують у картці організації",
        derived(crate::documents::common::returns::WAREHOUSE_RULE, &["date"])
    )]
    pub warehouse: Option<Ref<Warehouse>>,
    #[field(flatten)]
    pub prices: PricesFields,
    #[field(
        label = "Оплатити до",
        hint = "Порожнє — дата документа плюс строк оплати за договором"
    )]
    pub due_date: Option<Date>,
    /// The customs declaration is only for an export (`exportSale`, set by `fill`). Documents saved
    /// before the flag existed have it blank, and the fields are shown.
    #[field(
        label = "Митна декларація: номер",
        hint = "Для експорту (договір «Експорт» або покупець-нерезидент): номер МД, 18 знаків, наприклад 26UA100026000123A1. Нульова ставка підтверджується митною декларацією (пп. 195.1.1 ПКУ)",
        visible_when(Condition::field_in(Self::F.export_sale, &["", "true"]))
    )]
    pub customs_declaration_number: Option<String>,
    #[field(
        label = "Митна декларація: дата",
        hint = "Порожнє — дата документа. Податкові зобов'язання з експорту виникають на дату оформлення МД (п. 187.1 ПКУ)",
        visible_when(Condition::field_in(Self::F.export_sale, &["", "true"]))
    )]
    pub customs_declaration_date: Option<Date>,
    /// The sale is an export of goods (`common::is_export_sale`).
    #[field(label = "Експорт товарів", read_only, hidden)]
    pub export_sale: bool,
    /// The «Аналітика» block: the values of the organization's analytic types for the whole
    /// document. The core puts each on the sides whose account the type's rule allows (the revenue
    /// 70x, the cost of sales 90x: the point of sale, the project) and nowhere on the others (the
    /// settlements, the stock, VAT).
    #[field(label = "Аналітика")]
    pub analytics: Option<Analytics>,
}

/// The tables of «Реалізація товарів і послуг».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct SalesInvoiceTables {
    #[table(label = "Товари")]
    pub goods: Vec<SaleGoodsRow>,
    #[table(label = "Послуги")]
    pub services: Vec<SaleServiceRow>,
}

/// The totals of a sale are those of a trade document.
pub type SalesInvoiceTotals = TradeTotals;
