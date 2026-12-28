//! The structure of «Звіт про роздрібні продажі (Z-звіт)»: the header with the fiscal totals, the
//! tables of tax groups, sales and returns, and the totals. The form metadata (including the cash
//! order form command) is generated from them.

use module_sdk_ledger::analytics::Analytics;
use module_sdk_ledger::core_catalogs::{
    ContractData, ItemData, ItemKind, SALE_CONTRACTS, VAT_RATES, contract_kind_message,
};
use module_sdk_ledger::kernel::GrossAmount;
use module_sdk_ledger::kinds::{CashDesk, Contract, Counterparty, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::STOCK;
use module_sdk_ledger::typed::{DocFields, DocTables, DocTotals, FieldEnum, FieldSet, Ref};
use module_sdk_ledger::vat::{VAT_EVENTS, VatRate};

use super::{RESERVE_CASH_ORDER, RETAIL_SALES_REPORT};
use crate::documents::common::store_field_name;
use crate::documents::fields::StoreField;
use crate::model::catalogs::Store;
use crate::model::choice::RETAIL_CONTRACT_PARAM;
use crate::registers::{RetailExciseRecord, RetailSalesRecord, RetailStockRecord};

module_sdk_ledger::document_kind!(
    /// «Звіт про роздрібні продажі (Z-звіт)».
    pub RetailSalesReport = "retail.sales_report"
);
module_sdk_ledger::typed_document!(
    RetailSalesReport => header = ZReportHeader, tables = ZReportTables, totals = ZReportTotals
);

const TAXES_LABEL: &str = "Податкові групи";
pub(super) const SALES_LABEL: &str = "Продажі";
pub(super) const RETURNS_LABEL: &str = "Повернення";

/// A form of payment (a return's `paymentForm`; the header totals by form).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Pay {
    #[value(code = "CASH", label = "Готівка")]
    Cash,
    #[value(code = "CARD", label = "Платіжна картка")]
    Card,
    #[value(code = "OTHER", label = "Інша форма оплати")]
    Other,
}

impl Pay {
    /// The payment form of a draft row: a blank (or unknown) one is cash (the field's default).
    pub fn of(pay: Option<Pay>) -> Pay {
        // saturate: if a draft row's form of payment is blank, it is cash, the field's default (see
        // the doc above)
        pay.unwrap_or(Pay::Cash)
    }
}

/// Forms of payment.
pub const PAYMENT_FORMS: &[(&str, &str)] = Pay::OPTIONS;

/// The contract «Роздрібна торгівля» with «Неплатник» (soft) of a sale.
fn retail_contract(f: FieldMeta) -> FieldMeta {
    let kind = <ContractData as FieldSet>::F.kind.name();
    f.choice(ChoiceParam::value(RETAIL_CONTRACT_PARAM, json!(true)).soft().message(
        "Договір «{value}» укладено не з контрагентом «Неплатник»: роздрібний продаж оформлюють договором «Роздрібна торгівля»",
    ))
    .choice(
        ChoiceParam::values(kind, SALE_CONTRACTS)
            .soft()
            .message(&contract_kind_message(SALE_CONTRACTS)),
    )
}

/// The header of a Z-report: the store, the PRRO and the shift, the totals by the forms of
/// payment, the service cash, the cash order and the contract of «Неплатник».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ZReportHeader {
    #[field(flatten)]
    pub store: StoreField,
    #[field(
        key,
        label = "Фіскальний номер ПРРО",
        hint = "10 цифр; типово — з картки магазину",
        derived(crate::documents::derived::PRRO_FISCAL_NUMBER, &["store"])
    )]
    pub prro_fiscal_number: String,
    #[field(key, label = "Фіскальний номер Z-звіту")]
    pub z_fiscal_number: String,
    #[field(label = "Номер зміни", plain)]
    pub shift_number: Option<i64>,
    #[field(label = "Зміну відкрито", hint = "ДД.ММ.РРРР гг:хх", facet = "Строки")]
    pub shift_opened_at: Option<String>,
    #[field(label = "Зміну закрито", hint = "ДД.ММ.РРРР гг:хх", facet = "Строки")]
    pub shift_closed_at: Option<String>,
    #[field(label = "Продажі: готівка", facet = "Сума", default)]
    pub sales_cash: Amount,
    #[field(label = "Продажі: картка", facet = "Сума", default)]
    pub sales_card: Amount,
    #[field(label = "Продажі: інша форма", facet = "Сума", default)]
    pub sales_other: Amount,
    /// The rounding of the cash of the checks (Постанова НБУ № 25 п. 4, 4-1): what was received less
    /// the sum of the checks before it. The revenue and the base of VAT are the sum before.
    #[field(
        label = "Продажі: заокруглення готівки",
        hint = "Зі знаком, як у Z-звіті: отримано готівкою мінус сума чеків до заокруглення (−0,01 — отримано менше). Рядки продажу — до заокруглення; різниця — на 719 або 949",
        facet = "Сума"
    )]
    pub sales_rounding: Option<Amount>,
    #[field(label = "Повернення: готівка", facet = "Повернення", default)]
    pub returns_cash: Amount,
    #[field(label = "Повернення: картка", facet = "Повернення", default)]
    pub returns_card: Amount,
    #[field(label = "Повернення: інша форма", facet = "Повернення", default)]
    pub returns_other: Amount,
    #[field(
        label = "Повернення: заокруглення готівки",
        hint = "Зі знаком: видано готівкою мінус сума чеків повернення до заокруглення",
        facet = "Повернення"
    )]
    pub returns_rounding: Option<Amount>,
    /// The fiscal sum of the retail excise of the sales (ПКУ пп. 213.1.9). Blank: 5 % of the base in
    /// the sums of the goods.
    #[field(
        label = "Продажі: акцизний податок",
        hint = "Сума акцизного податку 5 % із Z-звіту. Порожньо — програма рахує акциз із сум рядків з пивом і алкоголем",
        facet = "Сума"
    )]
    pub sales_excise: Option<Amount>,
    #[field(
        label = "Повернення: акцизний податок",
        hint = "Сума акцизного податку в повернених чеках із Z-звіту",
        facet = "Повернення"
    )]
    pub returns_excise: Option<Amount>,
    /// The report is kept by the rule of the retail excise (`excise::write_mark`).
    #[field(label = "Роздрібний акциз враховано", read_only, hidden)]
    pub retail_excise: bool,
    /// Who took the money of «Інша форма оплати»; from the card of the store.
    #[field(
        label = "Платіжний агент",
        hint = "Для «іншої форми оплати»: служба доставки чи агрегатор, що прийняли оплату; сума — на розрахунках з ними (377) до «Надходження від платіжного агента». Типово — з картки магазину",
        party(role = crate::model::roles::PAYMENT_AGENT, extra),
        derived(crate::documents::derived::Z_REPORT_AGENT, &["store", "salesOther", "returnsOther"]),
        facet = "Розрахунки"
    )]
    pub agent: Option<Ref<Counterparty>>,
    #[field(
        label = "Договір з агентом",
        ctor = module_sdk_ledger::core_catalogs::contract_ref(
            Self::F.agent.name(),
            crate::documents::retail_agent_payment::AGENT_CONTRACTS
        ),
        derived(crate::documents::derived::Z_REPORT_AGENT_CONTRACT, &["store", "salesOther", "returnsOther"]),
        facet = "Розрахунки"
    )]
    pub agent_contract: Option<Ref<Contract>>,
    /// The desk the cash of the shift goes to ([`desk_of`]): the one whose card names the ПРРО of
    /// the report. Blank in a report kept before the field: the desk of the store.
    #[field(
        label = "Каса",
        hint = "Каса, на яку лягає готівка зміни: та, у картці якої вказано цей ПРРО, а якщо такої немає — каса магазину. Можна вибрати іншу",
        derived(crate::documents::derived::Z_REPORT_DESK, &["store", "prroFiscalNumber"]),
        facet = "Розрахунки"
    )]
    pub cash_desk: Option<Ref<CashDesk>>,
    /// The report is saved by the rules of the store card: the ПРРО is one of the shop, the other
    /// form of payment has its agent (`agent`). A report booked before them has no mark.
    #[field(label = "Звірено з карткою магазину", read_only, hidden)]
    pub checked_by_store_card: bool,
    /// The ПРРО was one of the shop when the report was accepted: a repost does not ask the card
    /// again, which may name another ПРРО since.
    #[field(label = "ПРРО цього магазину", read_only, hidden)]
    pub prro_of_store: bool,
    #[field(
        label = "Службове внесення",
        hint = "Лише звіряється: внесення оформлюють прибутковим касовим ордером",
        facet = "Сума",
        default
    )]
    pub service_in: Amount,
    #[field(
        label = "Службова видача",
        hint = "Лише звіряється: видачу (інкасацію) оформлюють видатковим касовим ордером",
        facet = "Сума",
        default
    )]
    pub service_out: Amount,
    #[field(label = "Офлайн-чеків")]
    pub offline_receipts: Option<i64>,
    /// The Z-report's cash order number (mod-cash).
    #[field(
        label = "Номер касового ордера",
        hint = "З наскрізної нумерації каси: ПКО на готівку, яку зміна здала в касу, або ВКО на готівку, видану з каси касирові ПРРО, коли на повернення її забракло",
        facet = "Розрахунки"
    )]
    pub cash_order_number: Option<String>,
    /// The kind of the cash order numbered [`Self::cash_order_number`] (`RECEIPT` / `EXPENSE`,
    /// `engine::cash::ORDER_KIND_FIELD`). The module writes it with the number (`fill`); the number
    /// is unique within the kind and the year (the key `pri_core_documents__ix_k_cash_order`).
    #[field(label = "Вид касового ордера", read_only, hidden)]
    pub cash_order_kind: Option<String>,
    #[field(
        label = "Договір",
        hint = "Договір «Роздрібна торгівля» з контрагентом «Неплатник»",
        meta = retail_contract,
        facet = "Розрахунки"
    )]
    pub contract: Option<Ref<Contract>>,
    /// The «Аналітика» block: the values of the organization's analytic types for the whole
    /// document. The core puts each on the sides whose account the type's rule allows (revenue 70x,
    /// cost of sales 90x: the point of sale, the project) and on no others (settlements, stock,
    /// VAT).
    #[field(label = "Аналітика")]
    pub analytics: Option<Analytics>,
}

/// The desk the cash of a Z-report goes to: `chosen` in the report, else the one of its store.
pub fn desk_of(chosen: Option<Ref<CashDesk>>, store: &Store) -> Option<Ref<CashDesk>> {
    chosen.or(store.cash_desk)
}

/// The table parts: the fiscal totals by tax group, the sales and the returns.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct ZReportTables {
    /// Fiscal totals of VAT, so a shop that is not a payer of VAT does not see them.
    #[table(label = TAXES_LABEL, applies(vat_payer()))]
    pub taxes: Vec<TaxLine>,
    /// The sales (the table keeps the name `goods` of the first version).
    #[table(label = SALES_LABEL, rename = "goods")]
    pub sales: Vec<SaleLine>,
    #[table(label = RETURNS_LABEL)]
    pub returns: Vec<ReturnLine>,
    /// The totals of a shift across the end of a day by the calendar days of its checks:
    /// the liabilities arise on the day of the sale (ПКУ п. 187.1 «б»).
    #[table(label = DAYS_LABEL)]
    pub check_days: Vec<DayLine>,
}

pub(super) const DAYS_LABEL: &str = "Розбивка за днями чеків";

/// The totals of one calendar day of checks in a shift that crosses midnight: the forms of payment
/// of that day's sales and returns (ПКУ п. 187.1 «б», п. 201.4: the tax invoice of the daily totals
/// is made on the day of the sale «незалежно від дати формування Z-звіт», ЗІР 101.06 № 44012).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct DayLine {
    #[field(
        label = "Дата",
        hint = "Календарний день, у який пробито чеки зміни; не пізніше дати Z-звіту"
    )]
    pub date: Date,
    #[field(label = "Продажі: готівка", default)]
    pub sales_cash: Amount,
    #[field(label = "Продажі: картка", default)]
    pub sales_card: Amount,
    #[field(label = "Продажі: інша форма", default)]
    pub sales_other: Amount,
    #[field(label = "Повернення: готівка", default)]
    pub returns_cash: Amount,
    #[field(label = "Повернення: картка", default)]
    pub returns_card: Amount,
    #[field(label = "Повернення: інша форма", default)]
    pub returns_other: Amount,
    #[field(
        label = "Продажі: заокруглення готівки",
        hint = "Заокруглення готівки в чеках продажу цього дня, зі знаком"
    )]
    pub sales_rounding: Option<Amount>,
    #[field(
        label = "Повернення: заокруглення готівки",
        hint = "Заокруглення готівки в чеках повернення цього дня, зі знаком"
    )]
    pub returns_rounding: Option<Amount>,
}

/// The VAT columns belong to a payer of VAT: a seller that is not one shows no VAT in its checks
/// (ст. 180, п. 201.1 ПКУ).
fn vat_payer() -> Visibility {
    Visibility::flag(ProfileFlag::VatPayer)
}

/// The label of a gross amount for a shop that is not a payer of VAT.
fn amount_of_non_payer(f: FieldMeta) -> FieldMeta {
    f.worded(vat_payer().not(), Some("Сума"), None)
}

/// The fiscal totals of a tax group of the Z-report.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct TaxLine {
    #[field(label = "Ставка ПДВ", ctor = enumeration(VAT_RATES))]
    pub rate: VatRate,
    #[field(label = "Продажі з ПДВ", default)]
    pub sales_gross: GrossAmount,
    #[field(label = "ПДВ продажів", default)]
    pub sales_vat: Amount,
    #[field(label = "Повернення з ПДВ", default)]
    pub returns_gross: GrossAmount,
    #[field(label = "ПДВ повернень", default)]
    pub returns_vat: Amount,
}

/// An item of a Z-report row: goods, an own product or a service sold in the shop (texts of
/// `validate::validate`).
fn sale_item(f: FieldMeta) -> FieldMeta {
    let kind = <ItemData as FieldSet>::F.kind.name();
    f.choice(ChoiceParam::is_group(false).message("«{value}» — група номенклатури, оберіть товар"))
        .choice(
            ChoiceParam::values(
                kind,
                &[
                    ItemKind::Goods.code(),
                    ItemKind::Product.code(),
                    ItemKind::Semi.code(),
                    ItemKind::Service.code(),
                ],
            )
            .message("«{value}» — не товар, не власна продукція і не послуга"),
        )
}

/// The fields a sale and a return share: what was sold, for how much, at which rate.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ZLineBase {
    #[field(
        label = "Номенклатура",
        meta = sale_item,
        hint = "Обов'язково для магазину з обліком за номенклатурою (АТТ)"
    )]
    pub item: Option<Ref<Item>>,
    #[field(
        label = "Найменування",
        hint = "Для рядка без номенклатури (НТТ): назва для податкової накладної"
    )]
    pub name: Option<String>,
    #[field(label = "Кількість", default)]
    pub qty: Qty,
    /// The revenue of the row with VAT (after discounts).
    #[field(label = "Сума з ПДВ", meta = amount_of_non_payer)]
    pub amount: GrossAmount,
    /// The row's rate, derived from the item and the organization's VAT status
    /// (`engine::vat::derive_line_rate`; пп. «а» п. 193.1, ст. 180 ПКУ). A row without an item gets
    /// 20 %.
    #[field(
        label = "Ставка ПДВ",
        applies = vat_payer(),
        meta = |f: FieldMeta| f.says_nothing(&[VatRate::NonPayer.code()]),
        hint = "Береться з картки номенклатури; змінену вручну програма не перезаписує — очистіть поле, щоб повернути типову",
        derived(module_sdk_ledger::vat::LINE_RATE_RULE, &["item"])
    )]
    pub vat_rate: Option<VatRate>,
    /// The calendar day of the row's checks: a shift that crosses midnight is split by the days of
    /// its checks. Blank means the date of the Z-report.
    #[field(
        label = "Дата чеків",
        hint = "Для зміни через межу дня — день, у який пробито чеки рядка (має бути в розбивці за днями чеків); порожньо — дата Z-звіту"
    )]
    pub check_date: Option<Date>,
}

/// A sales row.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SaleLine {
    #[field(flatten)]
    pub base: ZLineBase,
    #[field(label = "Облікова вартість", read_only, default)]
    pub sale: Amount,
    #[field(label = "ПДВ", applies = vat_payer(), read_only, default)]
    pub vat: Amount,
    /// The retail excise in the amount of the row; blank for goods without it.
    #[field(label = "Акцизний податок", read_only)]
    pub excise: Option<Amount>,
}

/// A row of the returns: with the day and the check of the sale and the form of the refund.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ReturnLine {
    #[field(flatten)]
    pub base: ZLineBase,
    #[field(
        label = "Дата продажу",
        hint = "Дата чека продажу: того самого дня — згортання з продажами, раніше — 704 і РК"
    )]
    pub sale_date: Date,
    #[field(label = "Фіскальний номер чека продажу")]
    pub sale_receipt: Option<String>,
    #[field(label = "Форма оплати", default_value(json!(Pay::Cash.code())))]
    pub payment_form: Option<Pay>,
    #[field(label = "Облікова вартість", read_only, default)]
    pub sale: Amount,
    #[field(
        label = "Переоцінка до поточної ціни",
        read_only,
        hint = "Повернення попереднього дня: товар повертається за обліковою вартістю дня продажу, різниця до поточної ціни — дооцінка (285) або уцінка (285 / 946)",
        default
    )]
    pub revaluation: Amount,
    #[field(label = "ПДВ", applies = vat_payer(), read_only, default)]
    pub vat: Amount,
    /// The retail excise in the amount of the row; blank for goods without it.
    #[field(label = "Акцизний податок", read_only)]
    pub excise: Option<Amount>,
}

/// The totals (`fill`).
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct ZReportTotals {
    #[field(no_meta)]
    pub sales: Option<Amount>,
    #[field(no_meta)]
    pub returns: Option<Amount>,
    #[field(no_meta)]
    pub vat: Option<Amount>,
    #[field(no_meta)]
    pub excise: Option<Amount>,
    #[field(no_meta)]
    pub sale: Option<Amount>,
    #[field(no_meta)]
    pub total: Option<Amount>,
}

/// The metadata of the document type.
pub(super) fn meta() -> DocumentTypeMeta {
    DocumentTypeMeta::of(
        RETAIL_SALES_REPORT,
        "Звіт про роздрібні продажі (Z-звіт)",
        "Звіти про роздрібні продажі (Z-звіти)")
.total_labels(&[("sales", "Продажі"), ("returns", "Повернення"), module_sdk_ledger::meta::total_labels::VAT, ("excise", "Акцизний податок"), ("sale", "Облікова вартість"), module_sdk_ledger::meta::total_labels::TOTAL])
    .moves(&[
        STOCK,
        module_sdk_ledger::cash::REGISTER,
        VAT_EVENTS,
        RetailStockRecord::CODE,
        RetailSalesRecord::CODE,
        RetailExciseRecord::CODE,
    ])
    .capability(Cap::RetailDailyReport)
    // The organization sells: the rate of the lines follows its status.
    .number_prefix("ЗРП-")
    .command(
        DocumentCommand::new(RESERVE_CASH_ORDER, "Присвоїти номер касового ордера")
            .hint("Резервує з наскрізної нумерації касових ордерів (касова книга) номер прибуткового ордера на готівкову виручку або видаткового — коли повернень готівкою більше, ніж продажів")
            .needs(&[store_field_name()]),
    )
    // Semantic groups (`facet` of the fields); the shop, the ПРРО and the numbers of the Z-report
    // and the shift are the report itself.
    .header_of::<ZReportHeader>()
    .tables_of::<ZReportTables>()
}
