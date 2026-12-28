//! The structures that trade documents share: the «Ціни» block with the currency of the contract
//! ([`PricesFields`]), the amounts of a goods or service row ([`LineFields`]), the table rows
//! ([`GoodsRow`], [`SaleGoodsRow`], [`ServiceRow`]) and the totals ([`TradeTotals`]). The headers
//! of the documents are in their folders (`<document>/model.rs`).
//!
//! **The currency.** Every trade document is in the currency of its contract (the field `contract`
//! of its header, a reference to the catalog `contract`): the amounts of its rows and totals are
//! [`CurAmount`] with `currency_of` that field, and the JSON value is a plain number. `App::build`
//! checks that every document with these rows has the field `contract` in its header. The hryvnia
//! figures of a foreign-currency document are the `…Uah` totals: the debt (`totalUah`), the VAT
//! base and the VAT in hryvnias (`baseUah`, `vatUah`, the figures of the VAT events and of the tax
//! invoice).
//!
//! The metadata of each field is generated from its declaration, and the snapshot `meta.sha256`
//! pins it byte for byte. The shared choice links are the functions of [`super::fields`]
//! (`meta = …`), so each is written in one place.

use module_sdk_ledger::analytics::Analytics;
use module_sdk_ledger::kernel::{CurAmount, Currency};
use module_sdk_ledger::kinds::{Currency as CurrencyItem, Item};
use module_sdk_ledger::links::Mentions;
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, DocFields, DocTotals, FieldEnum, Link, Ref};
use module_sdk_ledger::vat::VatRate;

use super::fields;
use super::purchase_receipt::PurchaseReceipt;
use super::sales_invoice::model::SalesInvoiceHeader;

/// How the prices of the rows relate to VAT (`vatMode`).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VatMode {
    /// Prices include VAT.
    #[value(code = "INCLUDED", label = "Ціни включають ПДВ")]
    Included,
    /// VAT is charged on top of prices.
    #[value(code = "EXCLUDED", label = "ПДВ зверху ціни")]
    Excluded,
    /// No VAT (non-payer or VAT-free operation).
    #[value(code = "NONE", label = "Без ПДВ")]
    None,
}

/// The «Ціни» fields of a document that `common::recalc_tables` recalculates, with the hidden VAT
/// status of the organization (`orgVatPayer`). The mode is a derived field
/// (`common::vat::derive_vat_mode`): it follows the seller, the contract and the export until the
/// accountant changes it by hand (`manualFields`). An organization that is not a VAT payer has no
/// choice, it is always «Без ПДВ» (ПКУ ст. 180, 183), so the field is not shown to it; documents
/// saved before the flag have it blank and show the field. Then the currency of the contract
/// ([`ContractCurrencyFields`]).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct PricesFields {
    #[field(
        label = "Ціни",
        hint = "Без договору — «Ціни включають ПДВ»; після вибору договору — як у договорі",
        visible_when(Condition::field_in(Self::F.org_vat_payer, &["", "true"])),
        derived(super::common::vat::VAT_MODE_RULE, &["counterparty", "contract"])
    )]
    pub vat_mode: Option<VatMode>,
    /// Whether the document's organization is a VAT payer (`recalc_tables`).
    #[field(label = "Організація — платник ПДВ", read_only, hidden)]
    pub org_vat_payer: bool,
    /// The contract's mode that the document took (`common::VAT_MODE_CONTRACT`).
    #[field(label = "Ціни договору на час вибору", read_only, hidden)]
    pub vat_mode_contract: Option<VatMode>,
    #[field(flatten)]
    pub contract_currency: ContractCurrencyFields,
}

/// The currency of a document in the foreign currency of its contract, as BAS shows it in the
/// header: the read-only «Валюта договору» and «Курс НБУ на дату документа», and the hidden flag
/// and code that the totals line reads. A document in hryvnias has none of them
/// (`common::put_currency`).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ContractCurrencyFields {
    #[field(
        label = "Валюта договору",
        read_only,
        computed,
        hint = "Береться з договору в іноземній валюті",
        visible_when(Condition::field_in(Self::F.foreign_currency, &["true"]))
    )]
    pub currency: Option<Ref<CurrencyItem>>,
    #[field(
        label = "Курс НБУ на дату документа",
        read_only,
        hint = "Курс НБУ валюти договору на дату документа",
        visible_when(Condition::field_in(Self::F.foreign_currency, &["true"]))
    )]
    pub currency_rate: Option<Rate>,
    /// The document is in the foreign currency of its contract: shows the read-only «Валюта
    /// договору» and «Курс НБУ».
    #[field(label = "Документ у валюті договору", read_only, hidden)]
    pub foreign_currency: bool,
    /// The code of the contract currency (`USD`), for the totals line.
    #[field(label = "Код валюти договору", read_only, hidden)]
    pub currency_code: Option<Currency>,
}

/// The fields of a trade table row that follow its item: the quantity, the price, the amounts in
/// the currency of the contract and the rate. Tab skips the VAT rate and the computed amounts:
/// «Номенклатура → Кількість → Ціна → наступний рядок». The VAT columns are hidden for an
/// organization that is not a VAT payer, because it charges no VAT (ПКУ ст. 180, 183) and its lines
/// are always «Без ПДВ» (the header `orgVatPayer`).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct LineFields {
    #[field(label = "Кількість")]
    pub qty: Qty,
    /// The price in the contract currency; a sale takes the selling price of the item until the
    /// accountant changes it (derived, `common::rows::derive_item_price`).
    #[field(
        label = "Ціна",
        derived(super::common::rows::ITEM_PRICE_RULE, &["item", "contract", "vatMode"])
    )]
    pub price: Price,
    /// `price × qty`: with VAT or without it by the mode of the document (`VatMode`).
    #[field(
        label = "Сума",
        default,
        read_only,
        skip_on_tab,
        currency_of = SalesInvoiceHeader::F.contract
    )]
    pub amount: CurAmount,
    #[field(
        label = "Ставка ПДВ",
        hint = "Береться з картки номенклатури, статусу продавця й договору; змінену вручну програма не перезаписує — очистіть поле, щоб повернути типову",
        skip_on_tab,
        visible_when(Condition::field_in(PricesFields::F.org_vat_payer, &["", "true"])),
        derived(module_sdk_ledger::vat::LINE_RATE_RULE, &["item", "counterparty", "contract", "vatMode"])
    )]
    pub vat_rate: Option<VatRate>,
    #[field(
        label = "ПДВ",
        default,
        read_only,
        skip_on_tab,
        visible_when(Condition::field_in(PricesFields::F.org_vat_payer, &["", "true"])),
        currency_of = SalesInvoiceHeader::F.contract
    )]
    pub vat: CurAmount,
    #[field(
        label = "Усього з ПДВ",
        default,
        read_only,
        skip_on_tab,
        visible_when(Condition::field_in(PricesFields::F.org_vat_payer, &["", "true"])),
        currency_of = SalesInvoiceHeader::F.contract
    )]
    pub total: CurAmount,
}

/// A row of goods: an item of a stock kind and its amounts (`customer_invoice.goods`).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct GoodsRow {
    #[field(label = "Номенклатура", meta = fields::goods_item)]
    pub item: Ref<Item>,
    #[field(flatten)]
    pub line: LineFields,
}

/// A goods row of a sale, which also has the row's exemption from the minimum VAT base.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SaleGoodsRow {
    #[field(label = "Номенклатура", meta = fields::goods_item)]
    pub item: Ref<Item>,
    #[field(flatten)]
    pub line: LineFields,
    #[field(
        label = "Виняток з мінімальної бази ПДВ",
        applies = module_sdk_ledger::Visibility::flag(module_sdk_ledger::ProfileFlag::VatPayer),
        ctor = enumeration(module_sdk_ledger::vat::min_base::EXEMPT_REASONS),
        hint = "Порожнє — база ПДВ не нижча за ціну придбання (п. 188.1 ПКУ): на різницю нараховуються податкові зобов'язання"
    )]
    pub min_base_exempt: Option<String>,
    /// The «Аналітика» block of the row: values of the analytic types that override those of the
    /// header. The core puts them on the revenue and the cost of sales of the row. The row is not
    /// split: the goods have one quantity and one batch.
    #[field(label = "Аналітика")]
    pub analytics: Option<Analytics>,
}

/// Why a service is provided free of charge: it decides the expense account of the liabilities of
/// its minimum base (НП(С)БО 16 п. 19, 20).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FreeServicePurpose {
    /// A service to a buyer to promote sales (a promotion, marketing): selling expenses, 93.
    #[value(
        code = "SALES_PROMOTION",
        label = "Стимулювання збуту (витрати на збут)"
    )]
    SalesPromotion,
    /// Any other free service: other operating expenses, 949.
    #[value(
        code = "OTHER",
        label = "Інше безоплатне надання (інші операційні витрати)"
    )]
    Other,
}

/// A service row of a sale: [`ServiceRow`] with the mark of a service provided free of charge. A
/// row at the price 0,00 is posted only with this mark: there is no revenue, and the liabilities
/// are on a base not lower than the purchase price of the service (пп. «б» пп. 14.1.13,
/// пп. 14.1.203, п. 188.1 ПКУ; ЦКУ ст. 904: a contract for a free service is lawful).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SaleServiceRow {
    #[field(label = "Номенклатура", meta = fields::service_item)]
    pub item: Ref<Item>,
    #[field(flatten)]
    pub line: LineFields,
    #[field(no_meta)]
    pub min_base_exempt: Option<String>,
    /// The receipt the service was bought by, of a service resold: its price is the least base of
    /// the row (п. 188.1 ПКУ «таких товарів/послуг»). Blank: the latest purchase of the service.
    #[field(
        label = "Акт придбання",
        meta = fields::act_of_resold_service,
        hint = "Для перевиставленої послуги — надходження, яким її придбано: база ПДВ не нижча за ціну саме цього акта (п. 188.1 ПКУ). Якщо не вказано, береться останнє надходження цієї послуги",
        skip_on_tab
    )]
    pub purchase_act: Option<Link<Mentions, PurchaseReceipt>>,
    #[field(
        label = "Безоплатно",
        hint = "Послугу надано без оплати (ціна 0,00): доходу немає, податкові зобов'язання з ПДВ з бази, не нижчої за ціну придбання послуги (п. 188.1 ПКУ), — на витрати підприємства"
    )]
    pub free_of_charge: bool,
    /// The purpose of a free service, which sets the account of the liabilities of its minimum
    /// base.
    #[field(
        label = "Призначення",
        default_value(json!(FreeServicePurpose::SalesPromotion.code())),
        visible_when(Condition::field_in(SaleServiceRow::F.free_of_charge, &["true"])),
        hint = "Безоплатна послуга покупцю для стимулювання збуту — податкові зобов'язання на рахунок 93; інше безоплатне надання — на 949"
    )]
    pub free_purpose: Option<FreeServicePurpose>,
    /// The revenue account of the row ([`super::common::service_revenue`]). A document of an
    /// earlier version has none.
    #[field(
        label = "Рахунок доходу",
        meta = super::common::service_revenue_field,
        hint = "Порожньо — рахунок доходу договору операційної оренди, а за іншим договором — послуг з облікової політики (703). 713 — оренда й суборенда, 719 — інша послуга поза основною діяльністю",
        skip_on_tab,
        derived(super::common::SERVICE_REVENUE_RULE, &["item", "contract"])
    )]
    pub revenue_account: Option<Account>,
    /// The «Аналітика» block of the row with «Розподілити рядок», which splits a revenue row
    /// between the stages of a contract (situation Ґ: the prices of the stages) or between the
    /// values of a dimension (В: weights, percents). The platform splits the revenue and the
    /// liability of the row, never the receivable (Дт 361).
    #[field(label = "Аналітика", split)]
    pub analytics: Option<Analytics>,
}

/// A service row: an item of the kind «послуга» and its amounts. Services have no column for the
/// exemption from the minimum base (the value is kept, because the posting reads it).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ServiceRow {
    #[field(label = "Номенклатура", meta = fields::service_item)]
    pub item: Ref<Item>,
    #[field(flatten)]
    pub line: LineFields,
    #[field(no_meta)]
    pub min_base_exempt: Option<String>,
}

/// The totals of a trade document (`common::recalc_tables`), none of them shown under the form: the
/// amounts of the rows in the currency of the contract and, for a foreign-currency document, the
/// hryvnias: the debt at the NBU rate of the document date, the VAT base and the VAT (the base in
/// hryvnias, its VAT by rate; the figures of the VAT events,
/// `engine.vat_events_match_document_totals`).
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct TradeTotals {
    #[field(no_meta, default, currency_of = SalesInvoiceHeader::F.contract)]
    pub amount: CurAmount,
    #[field(no_meta, default, currency_of = SalesInvoiceHeader::F.contract)]
    pub vat: CurAmount,
    #[field(no_meta, default, currency_of = SalesInvoiceHeader::F.contract)]
    pub total: CurAmount,
    /// The total at the NBU rate of the document date.
    #[field(no_meta)]
    pub total_uah: Option<Amount>,
    /// The VAT base in hryvnias (графа 10 of the tax invoice, the base of the VAT events).
    #[field(no_meta)]
    pub base_uah: Option<Amount>,
    /// The VAT in hryvnias on the base in hryvnias (the VAT of the events).
    #[field(no_meta)]
    pub vat_uah: Option<Amount>,
}

impl TradeTotals {
    /// The labels of the totals (`meta.documentTypes[].totalLabels`): the amount without VAT, the
    /// VAT and the total, in the contract currency, and their hryvnias.
    pub const LABELS: [(&'static str, &'static str); 6] = [
        module_sdk_ledger::meta::total_labels::AMOUNT,
        module_sdk_ledger::meta::total_labels::VAT,
        module_sdk_ledger::meta::total_labels::TOTAL,
        ("totalUah", "Усього, грн"),
        ("baseUah", "База ПДВ, грн"),
        ("vatUah", "ПДВ, грн"),
    ];
}
