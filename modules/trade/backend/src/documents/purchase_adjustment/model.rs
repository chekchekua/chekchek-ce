//! The data structure of «Коригування надходження»: the header [`PurchaseAdjustmentHeader`] (the
//! receipt whose price changes, the kind of the change, the supplier's document), the rows
//! [`AdjustmentRow`] (the price before and after, the change without VAT, its VAT and total, signed
//! so that a decrease is negative) and the totals [`PurchaseAdjustmentTotals`].

use module_sdk_ledger::kinds::{Contract, Counterparty, Item, Warehouse};
use module_sdk_ledger::links::Corrects;
use module_sdk_ledger::meta::{Condition, FieldMeta};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::{DocFields, DocTables, DocTotals, FieldEnum, Link, Ref};

use crate::documents::fields;
use crate::documents::purchase_receipt::{PurchaseReceipt, PurchaseReceiptHeader};

module_sdk_ledger::document_kind!(
    /// «Коригування надходження».
    pub PurchaseAdjustment = "trade.purchase_adjustment"
);
module_sdk_ledger::typed_document!(PurchaseAdjustment => header = PurchaseAdjustmentHeader, tables = PurchaseAdjustmentTables, totals = PurchaseAdjustmentTotals);

/// The kind of price change.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PriceChange {
    /// A discount of the supplier after the goods came (НП(С)БО 9 п. 9).
    #[value(code = "PRICE_DECREASE", label = "Зменшення ціни")]
    Decrease,
    /// A price rise agreed with the supplier after the goods came.
    #[value(code = "PRICE_INCREASE", label = "Збільшення ціни")]
    Increase,
}

/// The header of «Коригування надходження».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct PurchaseAdjustmentHeader {
    /// The supplier of the receipt: the deal party.
    #[field(
        label = "Постачальник",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.contract.name()),
        fill_from(Self::F.receipt, PurchaseReceiptHeader::F.counterparty),
        party(role = SUPPLIER, settles)
    )]
    pub counterparty: Ref<Counterparty>,
    #[field(
        label = "Договір",
        ctor = fields::deal_contract(Self::F.counterparty.name(), Side::Supplier),
        meta = module_sdk_ledger::settlements::main_contract::unsettled_field,
        fill_from(Self::F.receipt, PurchaseReceiptHeader::F.contract)
    )]
    pub contract: Ref<Contract>,
    /// The receipt whose price changes (posted).
    #[field(
        label = "Надходження",
        meta = fields::adjustment_base,
        hint = "Документ надходження, ціну товарів якого змінює постачальник"
    )]
    pub receipt: Link<Corrects, PurchaseReceipt>,
    #[field(
        label = "Склад",
        read_only,
        fill_from(Self::F.receipt, PurchaseReceiptHeader::F.warehouse)
    )]
    pub warehouse: Option<Ref<Warehouse>>,
    #[field(
        label = "Вид коригування",
        default_value(serde_json::json!(PriceChange::Decrease.code()))
    )]
    pub kind: PriceChange,
    /// The supplier's document of the change (an additional agreement, an act of adjustment).
    #[field(
        label = "Документ постачальника: номер",
        meta = FieldMeta::searched,
        hint = "Додаткова угода, акт коригування чи інший документ, яким погоджено зміну ціни (ст. 9 Закону № 996-XIV)"
    )]
    pub supplier_number: Option<String>,
    #[field(label = "Документ постачальника: дата")]
    pub supplier_date: Option<Date>,
    /// The difference of a price in the equivalent of a foreign currency ([`super::equivalent`]).
    #[field(
        label = "Різниця курсу еквівалента ціни",
        hint = "Договір у гривні, ціна — в еквіваленті валюти, оплата — за курсом дня платежу: різниця між надходженням і оплатою — інші операційні витрати (Дт 949 Кт 631) або дохід (Дт 631 Кт 719) на дату оплати, вартість товарів не змінюється. Документ складають датою оплати, до документа оплати",
        facet = "Ціни"
    )]
    pub equivalent_difference: bool,
    #[field(
        label = "Курс на дату надходження",
        hint = "Курс, за яким ціну перераховано в надходженні. Порожньо — курс НБУ на дату надходження",
        facet = "Ціни",
        visible_when(Condition::field_in(Self::F.equivalent_difference, &["true"]))
    )]
    pub equivalent_rate_receipt: Option<Rate>,
    #[field(
        label = "Курс на дату оплати",
        hint = "Курс, за яким ви платите за договором. Порожньо — курс НБУ на дату документа",
        facet = "Ціни",
        visible_when(Condition::field_in(Self::F.equivalent_difference, &["true"]))
    )]
    pub equivalent_rate_payment: Option<Rate>,
    #[field(
        label = "Сплачено, грн",
        hint = "Сума оплати з ПДВ, якщо ви платите частинами: різниця рахується лише на оплачену частину. Порожньо — оплачено все надходження",
        facet = "Ціни",
        visible_when(Condition::field_in(Self::F.equivalent_difference, &["true"]))
    )]
    pub equivalent_paid: Option<Amount>,
}

/// A row: an item of the receipt, the quantity whose price changes, the price before (that of the
/// receipt) and after, and the change.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct AdjustmentRow {
    #[field(label = "Номенклатура", meta = |f| fields::returned_item(f, PurchaseAdjustmentHeader::F.receipt.name()))]
    pub item: Ref<Item>,
    #[field(label = "Кількість")]
    pub qty: Qty,
    /// The price of the receipt (with or without VAT, as in the receipt).
    #[field(label = "Ціна до коригування", read_only, skip_on_tab)]
    pub old_price: Option<Price>,
    #[field(label = "Ціна після коригування")]
    pub new_price: Price,
    /// The change without VAT: negative for a decrease.
    #[field(label = "Зміна без ПДВ", default, read_only, skip_on_tab)]
    pub amount: Amount,
    #[field(label = "ПДВ зміни", default, read_only, skip_on_tab)]
    pub vat: Amount,
    #[field(label = "Зміна з ПДВ", default, read_only, skip_on_tab)]
    pub total: Amount,
}

/// The tables of «Коригування надходження».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct PurchaseAdjustmentTables {
    #[table(label = "Товари")]
    pub goods: Vec<AdjustmentRow>,
}

/// The totals: the change without VAT, its VAT and total (negative for a decrease).
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct PurchaseAdjustmentTotals {
    #[field(no_meta, default)]
    pub amount: Amount,
    #[field(no_meta, default)]
    pub vat: Amount,
    #[field(no_meta, default)]
    pub total: Amount,
}
