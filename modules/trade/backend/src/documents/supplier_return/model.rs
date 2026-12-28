//! «Повернення товарів постачальнику» as a structure: the header [`SupplierReturnHeader`] (the
//! receipt it is based on), the rows of goods ([`SupplierReturnGoodsRow`]) and the totals of a
//! trade document ([`TradeTotals`]).

use module_sdk_ledger::kinds::{
    Contract, Counterparty, Item, SupplierInvoiceForPayment, Warehouse,
};
use module_sdk_ledger::links::{Pays, Returns};
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::{ByCap, DocFields, DocTables, Link, Ref};

use crate::documents::fields;
use crate::documents::model::{LineFields, PricesFields, TradeTotals};
use crate::documents::purchase_receipt::{PurchaseReceipt, PurchaseReceiptHeader};

module_sdk_ledger::document_kind!(
    /// «Повернення товарів постачальнику».
    pub SupplierReturn = "trade.supplier_return"
);
module_sdk_ledger::typed_document!(SupplierReturn => header = SupplierReturnHeader, tables = SupplierReturnTables, totals = TradeTotals);

/// The hint of «Оплату повернутого товару зараховано в аванс» of a return to the supplier.
const CREDIT_HINT: &str = "Кошти, сплачені постачальнику за повернений товар, не повертаються, а зараховуються в оплату наступних поставок за договором (чи за рахунком, указаним нижче): постачальник складає РК до ПН поставки датою повернення і ПН на аванс тією ж датою (п. 187.1 «а», 192.1 ПКУ), обидва документи реєструються як вхідні. Без позначки переплата — борг постачальника: ПН на наступну поставку — на всю суму";

/// The header of «Повернення товарів постачальнику».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SupplierReturnHeader {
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
    #[field(
        label = "Склад",
        hint = "Типові склади вказують у картці організації",
        derived(crate::documents::common::returns::WAREHOUSE_RULE, &["receipt"])
    )]
    pub warehouse: Ref<Warehouse>,
    #[field(
        label = "Надходження",
        meta = |f| fields::return_base(f, "надходження"),
        hint = "Документ надходження, за яким повертаються товари"
    )]
    pub receipt: Option<Link<Returns, PurchaseReceipt>>,
    #[field(flatten)]
    pub prices: PricesFields,
    #[field(label = "Причина повернення")]
    pub reason: Option<String>,
    /// «Оплату повернутого товару зараховано в аванс», shown to a VAT payer only.
    #[field(
        label = "Оплату повернутого товару зараховано в аванс",
        hint = CREDIT_HINT,
        visible_when(Condition::field_in(PricesFields::F.org_vat_payer, &["", "true"]))
    )]
    pub credit_as_advance: bool,
    /// «Зарахувати за рахунком»: the invoice of the supplies the credited money pays for; blank
    /// means the supplies of the contract ([`module_sdk_ledger::settlements::credited_to`]).
    #[field(
        label = "Зарахувати за рахунком",
        hint = "Рахунок постачальника, в оплату якого сторони зарахували гроші, — наприклад, рахунок повернутого товару, коли домовлено про заміну. Порожнє — аванс без рахунку: його бере найближче надходження за договором, хоч за яким рахунком",
        meta = |f| fields::credit_invoice(f, Self::F.counterparty.name(), Self::F.contract.name()),
        visible_when(Condition::field_in(PricesFields::F.org_vat_payer, &["", "true"])
            .and(Condition::field_in(Self::F.credit_as_advance, &["true"])))
    )]
    pub credit_invoice: Option<Link<Pays, ByCap<SupplierInvoiceForPayment>>>,
}

/// A row of goods of a return to the supplier: an item of the receipt and its amounts.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SupplierReturnGoodsRow {
    #[field(label = "Номенклатура", meta = |f| fields::returned_item(f, SupplierReturnHeader::F.receipt.name()))]
    pub item: Ref<Item>,
    #[field(flatten)]
    pub line: LineFields,
}

/// The tables of «Повернення товарів постачальнику».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct SupplierReturnTables {
    #[table(label = "Товари")]
    pub goods: Vec<SupplierReturnGoodsRow>,
}
