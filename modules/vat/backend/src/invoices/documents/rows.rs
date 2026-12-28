//! The table of goods and services of tax invoices, adjustments and incoming tax invoices:
//! metadata, recalculation, validation and the details that ЄРПН requires. The sums by rate are
//! computed by pure functions ([`crate::domain::rows`]).

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::core_catalogs::{ContractData, Item, ItemData, ItemKind, Unit, VAT_RATES};
use module_sdk_ledger::kernel::{GrossAmount, NetAmount, ROUNDING, VatSplit};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocFields, DocTables, DocTotals, FieldId, FieldName, FieldSet, FieldValue, LineRef, Ref,
    TypedRow,
};
use module_sdk_ledger::vat::VatRate;
use module_sdk_ledger::vat::benefits::{contract_benefit_code, item_benefit_code};

use crate::domain::rows::{RateSums, code_is_well_formed, sums_by_vat_rate, tolerance};
use crate::invoices::documents::TAX_ADJUSTMENT;
use crate::invoices::documents::tax_adjustment::TaxAdjustmentHeader;
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::model::codes::{AdjustmentReason, FirstEvent, RowReason};
use crate::model::reasons::ReasonType;
use crate::rules::VatNotice;

/// Name of the table part with goods and services.
pub const ROWS: &str = InvoiceTables::F.goods.name();

/// A row of goods and services of a tax invoice and an incoming tax invoice or adjustment (графи
/// 3–12 ПН, п. 16 Порядку № 1307). The amounts are in hryvnias (the documents are `hryvnia_only`):
/// the volume of supply without VAT (графа 10), its VAT (графа 11) and the amount with VAT.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct InvoiceRow {
    /// A search key of the rows (form B): finds the tax invoices of an item, for the goods bought
    /// with the compensated credit (`compensating::compensated_goods`).
    #[field(label = "Номенклатура", key)]
    pub item: Option<Ref<Item>>,
    // The description, the code and the unit of the item until the accountant changes them
    // ([`super::derived`]).
    #[field(
        label = "Опис товару / послуги",
        hint = "Якщо не заповнено — найменування номенклатури",
        derived(super::derived::ROW_DESCRIPTION, &["item"])
    )]
    pub description: Option<String>,
    #[field(
        label = "Код УКТ ЗЕД / ДКПП",
        hint = "Без коду ЄРПН не прийме податкову накладну",
        derived(super::derived::ROW_CODE, &["item"])
    )]
    pub uktzed: Option<String>,
    #[field(
        label = "Одиниця виміру",
        derived(super::derived::ROW_UNIT, &["item"])
    )]
    pub unit: Option<Ref<Unit>>,
    // графа 6 ПН: the quantity of a part of a supply is a decimal fraction (5,8333 шт of a tax
    // invoice for the part of a shipment above an advance; the price stays the price of supply in
    // hryvnias and kopecks, п. 201.1 «е», «є» ПКУ, Порядок № 1307, п. 16 пп. 4, 5). The form takes
    // up to 12 decimals (`Decimal12Column_R` of J1201016, J1201216).
    #[field(
        label = "Кількість",
        hint = "До 12 знаків після коми: частка постачання — десятковим дробом"
    )]
    pub qty: Option<InvoiceQty>,
    // графа 7: up to 12 decimals (`Decimal12Column_R`), the shortest fraction that gives графа 10
    // ([`InvoicePrice::fit`], ЗІР 101.16 № 32703, № 38229)
    #[field(label = "Ціна без ПДВ")]
    pub price: Option<InvoicePrice>,
    #[field(label = "Обсяг постачання без ПДВ")]
    pub amount: NetAmount,
    // The rate the operation forces (an exempt or export contract), otherwise the rate of the item,
    // otherwise the basic rate on the date (п. 193.1 ПКУ), until the accountant changes it; a
    // written document keeps the rate it took while the item, counterparty, contract and date stay
    // the same. It is a derived field and not `default_value` 20, which would keep 20 % over the 7
    // % of the item ([`super::derived::row_rate`]). The choices are the rates of a supply by a VAT
    // payer (`NON_PAYER` is a status of a party, not of a supply).
    #[field(
        label = "Ставка ПДВ",
        ctor = enumeration(VAT_RATES),
        derived(
            super::derived::ROW_RATE,
            &["item", "counterparty", "contract", "date"]
        )
    )]
    pub vat_rate: VatRate,
    // графа 9 ПН (Порядок № 1307, п. 16 пп. 7): of the contract, else of the item card, while
    // the row is exempt ([`super::derived::row_benefit_code`])
    #[field(
        label = "Код пільги",
        hint = "Для операцій, звільнених від оподаткування: код пільги з Довідника податкових пільг ДПС (8 цифр, група 1406…; пільга, якої в довідниках ще немає, — 99999999). Якщо не заповнено — з договору або картки номенклатури",
        derived(super::derived::ROW_BENEFIT_CODE, &["item", "contract", "vatRate"])
    )]
    pub benefit_code: Option<String>,
    #[field(
        label = "Сума ПДВ",
        read_only,
        hint = "Розраховується від обсягу без ПДВ; допускається відхилення округлення 1 коп.",
        default
    )]
    pub vat: Amount,
    #[field(label = "Сума з ПДВ", read_only, default)]
    pub total: GrossAmount,
}

impl InvoiceRow {
    /// The quantity of the row (графа 6), zero when blank.
    pub fn quantity(&self) -> InvoiceQty {
        // saturate: a blank of a row of a tax invoice is zero, as the form shows it (an advance has no quantity or price: Порядок № 1307 п. 16, графи 5–7)
        self.qty.unwrap_or(InvoiceQty::ZERO)
    }

    /// The price of the row (графа 7), zero when blank.
    pub fn unit_price(&self) -> InvoicePrice {
        // saturate: as the quantity
        self.price.unwrap_or(InvoicePrice::ZERO)
    }

    /// The base and the VAT of the row by its rate ([`crate::domain::rows::sums_by_vat_rate`]).
    pub fn rate_sums(&self) -> (VatRate, Amount, Amount) {
        (self.vat_rate, self.amount.amount(), self.vat)
    }
}

/// The table part of a tax invoice and an incoming tax invoice or adjustment.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct InvoiceTables {
    #[table(label = "Товари / послуги")]
    pub goods: Vec<InvoiceRow>,
}

/// A row of the registration of a supplier's tax invoice: the invoice row and the mark of a
/// purchase of non-current assets. The mark goes to графа 5 of table 2.1 and графа 3.2 of table 2.2
/// of Д1: «У графі проставляється позначка "+" у разі здійснення операцій з придбання (будівництва,
/// спорудження, створення) необоротних активів» (footnotes ** / * of the form, наказ Мінфіну № 21 у
/// ред. № 400). A source with `Cap::AssetAcquisition` (a receipt of non-current assets) fills the
/// mark. It is set by hand for capital works received by «Надходження товарів і послуг», for a
/// registration without a source and for the invoice of an advance for an asset
/// (`vat.incoming_tax_invoice::asset_mark`).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct IncomingInvoiceRow {
    #[field(flatten)]
    pub line: InvoiceRow,
    #[field(
        label = "Придбання необоротних активів",
        hint = "«+» у графі 5 т. 2.1 (3.2 т. 2.2) Д1",
        default
    )]
    pub non_current_assets: bool,
    /// The card of the asset the row pays for, while no document of its receipt names it: an
    /// advance, capital works. Its liabilities of ст. 199 ПКУ join the initial cost
    /// ([`crate::invoices::queries::compensating::capitalized`]), and the row counts as marked.
    #[field(
        label = "Необоротний актив",
        hint = "Для авансу за необоротний актив: картка майбутнього об'єкта. ПЗ за ст. 199 ПКУ йдуть у його первісну вартість (Дт 15 Кт 641), а не у витрати. ПН на підставі надходження необоротних активів бере активи з нього"
    )]
    pub asset: Option<Ref<FixedAsset>>,
}

/// The table part of a registration of the supplier's tax invoice.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct IncomingInvoiceTables {
    #[table(label = "Товари / послуги")]
    pub goods: Vec<IncomingInvoiceRow>,
}

/// The numbering of the rows of an issued tax invoice that an adjustment corrects: the invoice rows
/// from 1, then the new rows of its earlier adjustments in their order; a corrected row drops out
/// ([`crate::invoices::documents::tax_adjustment::groups::current_lines`]; Порядок № 1307 п. 23).
pub struct TaxInvoiceLine;

impl module_sdk_ledger::typed::LineSpace for TaxInvoiceLine {
    const ROW: &'static str = "рядок податкової накладної";
}

/// A row of an issued adjustment: the change of the tax invoice row (`qty`, `price`, `amount`,
/// `vat`, by which the liabilities change), the number of the adjusted invoice row (графа 1), the
/// reason code of the row (графа 2.1) and its group of correction.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct AdjustmentRow {
    #[field(
        label = "№ рядка ПН, що коригується",
        plain,
        hint = "Якщо не заповнено — поточний рядок ПН з тією самою номенклатурою (з урахуванням попередніх РК); нова номенклатура в РК на збільшення — новий рядок"
    )]
    pub invoice_line: Option<LineRef<TaxInvoiceLine>>,
    #[field(flatten)]
    pub line: InvoiceRow,
    #[field(
        label = "Код причини коригування",
        hint = "Якщо не заповнено — за причиною коригування в шапці"
    )]
    pub reason_code: Option<RowReason>,
    // The group of correction (п. 23 Порядку № 1307): the invoice row with «−» and the new row with
    // the corrected indicators. It is computed on save from the current rows of the invoice (after
    // the earlier adjustments).
    #[field(label = "Кількість у рядку ПН (рядок зі знаком «−»)", read_only)]
    pub qty_before: Option<InvoiceQty>,
    #[field(label = "Ціна в рядку ПН", read_only)]
    pub price_before: Option<InvoicePrice>,
    #[field(label = "Обсяг у рядку ПН", read_only)]
    pub amount_before: Option<Amount>,
    #[field(label = "ПДВ у рядку ПН", read_only)]
    pub vat_before: Option<Amount>,
    #[field(
        label = "№ нового рядка",
        plain,
        read_only,
        hint = "Новий рядок з виправленими показниками отримує номер, якого не було в ПН (п. 23 Порядку № 1307)"
    )]
    pub new_line: Option<i64>,
    #[field(
        label = "Опис після коригування",
        read_only,
        hint = "Опис нового рядка (зі знаком «+»), якщо опис у рядку розрахунку змінено вручну; інакше новий рядок має опис рядка ПН"
    )]
    pub description_after: Option<String>,
    #[field(label = "Кількість після коригування", read_only)]
    pub qty_after: Option<InvoiceQty>,
    #[field(label = "Ціна після коригування", read_only)]
    pub price_after: Option<InvoicePrice>,
    #[field(label = "Обсяг після коригування", read_only)]
    pub amount_after: Option<Amount>,
    #[field(label = "ПДВ після коригування", read_only)]
    pub vat_after: Option<Amount>,
}

/// The table part of an issued adjustment.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct AdjustmentTables {
    #[table(label = "Товари / послуги")]
    pub goods: Vec<AdjustmentRow>,
}

/// The totals of a tax document: the sums of its rows (`recalc_document_rows`;
/// `engine.document_lines_equal_totals`) and, of an issued tax invoice, the kopecks of
/// [`balance_vat_to_rate_totals`] ([`VAT_ROUNDING`]).
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct InvoiceTotals {
    #[field(no_meta, default)]
    pub amount: Amount,
    #[field(no_meta, default)]
    pub vat: Amount,
    #[field(no_meta, default)]
    pub total: Amount,
    #[field(no_meta)]
    pub vat_rounding: Option<Amount>,
}

impl InvoiceTotals {
    /// The labels of the totals (`meta.documentTypes[].totalLabels`).
    pub const LABELS: [(&'static str, &'static str); 4] = [
        module_sdk_ledger::meta::total_labels::AMOUNT,
        module_sdk_ledger::meta::total_labels::VAT,
        module_sdk_ledger::meta::total_labels::TOTAL,
        ("vatRounding", "Округлення ПДВ"),
    ];
}

impl InvoiceTotalsDraft {
    /// The total with VAT of a document read as a draft. A blank one is zero, like the field
    /// (`#[field(default)]`: a document without rows).
    pub fn total_amount(&self) -> Amount {
        // saturate: a blank total of a row is zero, as the form shows it
        self.total.unwrap_or(Amount::ZERO)
    }
}

/// Field metadata of a row.
pub fn row_fields() -> Vec<FieldMeta> {
    InvoiceRow::field_metas()
}

/// Table metadata of the rows.
pub fn rows_table() -> TableMeta {
    TableMeta::of(InvoiceTables::F.goods, InvoiceTables::F.goods.label())
}

/// The reason codes of a row adjustment (графа 2.1 of the adjustment calculation, додаток 2 до ПН):
/// the ДПС directory of conventional codes (Порядок № 1307 п. 23: ДПС «визначає умовні коди причин
/// коригування … та забезпечує їх оприлюднення»), taken from the text in «Дебет-Кредит» of
/// 24.09.2021 (unverified: check on tax.gov.ua). Codes 302–304 have not been used since 01.10.2021.
pub const ROW_REASON_CODES: &[(&str, &str)] = RowReason::OPTIONS;

/// The reason code of an adjustment of a consolidated tax invoice of п. 199.1 ПКУ (code 2): the
/// annual recalculation of the share (п. 199.4 ПКУ).
pub const REASON_CONSOLIDATED_199: &str = RowReason::Consolidated1991.code();

/// Table metadata of the rows of an issued adjustment ([`AdjustmentRow`]).
pub fn adjustment_rows_table() -> TableMeta {
    TableMeta::of(AdjustmentTables::F.goods, AdjustmentTables::F.goods.label())
}

/// Largest number of decimals of a quantity (графа 6 ПН, графи 7, 10 РК: `Decimal12Column_R`).
pub const QTY_MAX_SCALE: u32 = 12;

/// The quantity of a row of a tax document (графа 6 ПН, графи 7, 10 РК): a decimal fraction,
/// because it can be the quantity of a part of a supply (5,8333 шт in a tax invoice for the part of
/// a shipment above an advance, п. 201.1 «е», «є» ПКУ, Порядок № 1307, п. 16 пп. 4, 5). The form
/// takes up to [`QTY_MAX_SCALE`] decimals (`Decimal12Column_R` of J1201016, J1201216), so this is
/// not the stock [`Qty`] with 3 decimals. It is kept normalized and stored as text with at least 3
/// decimals (`5.000`, `5.8333`), like the other quantities of the system. A value with more
/// decimals is still read (the check of the document names it, [`InvoiceQty::fits_the_form`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(transparent)]
pub struct InvoiceQty(Decimal);

impl InvoiceQty {
    /// No quantity.
    pub const ZERO: InvoiceQty = InvoiceQty(Decimal::ZERO);
    /// One unit.
    pub const ONE: InvoiceQty = InvoiceQty(Decimal::ONE);

    /// The quantity of a decimal (normalized: `5.000` is `5`).
    pub fn of(value: Decimal) -> Self {
        InvoiceQty(value.normalize())
    }

    /// Makes a row quantity from a stock quantity.
    pub fn of_qty(qty: Qty) -> Self {
        Self::of(qty.decimal())
    }

    /// The number.
    pub fn value(self) -> Decimal {
        self.0
    }

    pub fn is_zero(self) -> bool {
        self.0.is_zero()
    }

    pub fn is_positive(self) -> bool {
        self.0.is_sign_positive() && !self.0.is_zero()
    }

    pub fn is_negative(self) -> bool {
        self.0.is_sign_negative() && !self.0.is_zero()
    }

    /// The quantity has no more decimals than the form takes ([`QTY_MAX_SCALE`]).
    pub fn fits_the_form(self) -> bool {
        self.0.scale() <= QTY_MAX_SCALE
    }

    /// The stored text: at least 3 decimals (`5.000`), more when the quantity has them
    /// (`5.8333`).
    pub fn text(self) -> String {
        let mut q = self.0;
        if q.scale() < 3 {
            q.rescale(3);
        }
        q.to_string()
    }

    /// `price × qty` rounded to kopecks.
    pub fn times(self, price: InvoicePrice) -> Amount {
        Amount::new(price.value() * self.0)
    }
}

pub use module_sdk_ledger::kernel::{InvoicePrice, PRICE_MAX_SCALE};

impl module_sdk_ledger::typed::FieldValue for InvoiceQty {
    const KINDS: &'static [module_sdk_ledger::meta::FieldKind] =
        &[module_sdk_ledger::meta::FieldKind::Decimal];
    fn field_meta(name: &str, label: &str) -> FieldMeta {
        FieldMeta::decimal(name, label)
    }
    fn read_value(key: &str, v: Option<&Value>) -> Result<Option<Self>> {
        Ok(module_sdk_ledger::fields::value::opt_decimal(key, v)?.map(InvoiceQty::of))
    }
    fn write_value(&self) -> Value {
        Value::String(self.text())
    }
}

/// The volume without VAT of a row (графа 10), zero when blank.
pub fn row_amount(row: &Row) -> Result<Amount> {
    Ok(row
        .read(InvoiceRow::F.amount)?
        // saturate: a blank amount in a row is zero, as the form shows it
        .map_or(Amount::ZERO, NetAmount::amount))
}

/// The VAT of a row (графа 11), zero when blank.
pub fn row_vat(row: &Row) -> Result<Amount> {
    row.read_or_default(InvoiceRow::F.vat)
}

/// The volume with VAT of a row: a blank volume or VAT adds nothing.
pub fn row_gross(row: &Row) -> Result<Amount> {
    Ok(row_amount(row)? + row_vat(row)?)
}

/// The code of the rate of a row (графа 8; blank — `""`).
pub fn row_rate_code(row: &Row) -> Result<String> {
    Ok(row
        .read(InvoiceRow::F.vat_rate)?
        .map(|r| r.code().to_string())
        // saturate: a row without a rate has no code of the rate
        .unwrap_or_default())
}

/// The quantity of a row (графа 6), zero when blank.
pub fn row_qty(row: &Row) -> Result<InvoiceQty> {
    row.read_or_default(InvoiceRow::F.qty)
}

/// The stored text of a quantity ([`InvoiceQty::text`]).
pub fn qty_text(qty: InvoiceQty) -> String {
    qty.text()
}

/// `price × qty` rounded to kopecks.
pub fn price_times(price: InvoicePrice, qty: InvoiceQty) -> Amount {
    qty.times(price)
}

/// The unit price without VAT of a row of `net` for `qty` (графа 7 of the tax invoice, «ціна
/// постачання одиниці товару/послуги без ПДВ», пп. «є» п. 201.1 ПКУ, п. 16 Порядку № 1307): the
/// price of the primary document `hint` if it gives `net`, otherwise the shortest fraction of up to
/// 12 decimals that does ([`InvoicePrice::fit`]); `None` without a quantity. Every builder of tax
/// invoice rows takes the price from here (the type 14 rows of a currency act too).
pub fn unit_price(
    net: Amount,
    qty: InvoiceQty,
    hint: Option<InvoicePrice>,
) -> Option<InvoicePrice> {
    InvoicePrice::fit(net, qty.value(), hint)
}

/// Sets the field of a row to the stored form of `value` (always written, as the recalculation
/// writes its figures: `100` becomes `100.00`).
pub fn set<T: FieldValue>(row: &mut Row, field: FieldId<T, impl Sized>, value: T) {
    row.insert(field.name().to_string(), value.write_value());
}

/// Writes a derived field of a row (the description, the code, the unit, the rate, the code of the
/// benefit: [`super::derived`]) that the module deliberately takes from a base document, an import
/// or a command. The field is marked as taken, so its rule does not derive it again while the item of
/// the row stays (`module_sdk_ledger::meta::derived::set_taken_value`).
pub fn set_taken<T: FieldValue>(row: &mut Row, field: FieldId<T, impl Sized>, value: T) {
    module_sdk_ledger::meta::derived::set_taken_value(row, field.name(), value.write_value());
}

/// Marks the derived fields of a row copied from a base document (the description, the code, the
/// unit, the rate, the code of the benefit: [`super::derived`]) as taken on purpose, so
/// the rules of the fields keep the values of the base document.
pub fn mark_taken(row: &mut Row) {
    let f = InvoiceRow::F;
    for field in [
        f.description.name(),
        f.uktzed.name(),
        f.unit.name(),
        f.vat_rate.name(),
        f.benefit_code.name(),
    ] {
        if !module_sdk_ledger::fields::value::is_blank(row.get(field)) {
            module_sdk_ledger::meta::derived::take(row, field);
        }
    }
}

/// Copies the stored value of a field (its JSON as it is) from one row to another. A field that the
/// source does not have is left as it is.
pub fn copy_field(from: &Row, to: &mut Row, field: FieldName) {
    if let Some(v) = from.get(field.as_ref()) {
        to.insert(field.as_ref().to_string(), v.clone());
    }
}

/// [`copy_field`] into a blank field only.
pub fn fill_field(from: &Row, to: &mut Row, field: FieldName) {
    if module_sdk_ledger::fields::value::is_blank(to.get(field.as_ref())) {
        copy_field(from, to, field);
    }
}

/// Removes the fields from a row.
pub fn remove_fields(row: &mut Row, fields: &[FieldName]) {
    for f in fields {
        row.remove(f.as_ref());
    }
}

/// The code of the VAT benefit of an exempt row of the tax document `doc` (графа 9 of the tax
/// invoice, графа 3 of table 2 of Д4): the code of the row, or else of the contract of the document
/// (`contract.vatBenefitCode` of a contract without VAT), or else of the item card; `None` if none
/// of them names one.
pub fn benefit_code_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    row: &Row,
) -> Result<Option<String>> {
    if let Some(code) = row
        .read(InvoiceRow::F.benefit_code)?
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
    {
        return Ok(Some(code));
    }
    let contract = doc
        .header
        .read(TaxInvoiceHeader::F.contract)?
        .map(|c| c.id());
    if let Some(code) = contract_benefit_code(ctx, contract.as_ref())? {
        return Ok(Some(code));
    }
    match row.read(InvoiceRow::F.item)? {
        Some(i) => item_benefit_code(ctx, &i.id()),
        None => Ok(None),
    }
}

/// Whether a row of `doc` bears the conditional code of a benefit that the handbooks of the ДПС do
/// not have yet: the form then names the norm of the exemption (Порядок № 1307 п. 16 пп. 7).
pub fn names_exemption_norm(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<bool> {
    for row in doc.rows(ROWS) {
        if row.read(InvoiceRow::F.vat_rate)? == Some(VatRate::Exempt)
            && benefit_code_of(ctx, doc, row)?.as_deref()
                == Some(module_sdk_ledger::vat::VAT_BENEFIT_CONDITIONAL)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The norm of the exemption that the tax invoice `invoice` names (Порядок № 1307
/// п. 16 пп. 7): its own field, or else the basis of the contract (`contract.vatExemptBasis`).
pub fn exemption_norm(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    invoice: &Document,
) -> Result<Option<String>> {
    let filled =
        |text: Option<String>| text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    if let Some(own) = filled(invoice.header.read(TaxInvoiceHeader::F.benefit_norm)?) {
        return Ok(Some(own));
    }
    let Some(contract) = invoice.header.read(TaxInvoiceHeader::F.contract)? else {
        return Ok(None);
    };
    match ctx.catalog_item_opt(&contract.id())? {
        Some(card) => Ok(filled(card.data.read(ContractData::F.vat_exempt_basis)?)),
        None => Ok(None),
    }
}

/// Whether an item card is a service (a malformed stored kind is an error naming the field).
pub fn is_service(item: &CatalogItem) -> Result<bool> {
    Ok(item.data.read(ItemData::F.kind)? == Some(ItemKind::Service))
}

/// «Обсяг постачання без ПДВ» typed in a row with a price: the volume stays and the quantity is
/// recalculated, amount ÷ price (графа 6 of a part of a supply is a decimal fraction, up to 12
/// decimals). The advance of 16 666,67 for a service of 150 000,00 is 0,111111133333 of it.
/// Otherwise the recalculation would take the typed volume for a stale one and put quantity × price
/// over it. A row without a price or a quantity keeps the volume anyway ([`recalc_row`]).
pub fn follow_typed_volume(doc: &mut Document, changed: &[String]) -> Result<()> {
    let f = InvoiceRow::F;
    for (i, row) in doc.rows_mut(ROWS).iter_mut().enumerate() {
        let path = format!("{ROWS}[{i}].{}", f.amount.name());
        if !changed.contains(&path) || row.blank_at(f.qty) {
            continue;
        }
        let (price, volume) = (row.read_or_default(f.price)?, row_amount(row)?);
        if !price.is_positive() || !volume.is_positive() {
            continue;
        }
        if !price.gives(volume, row_qty(row)?.value()) {
            let share =
                (volume.decimal() / price.value()).round_dp_with_strategy(QTY_MAX_SCALE, ROUNDING);
            set(row, f.qty, InvoiceQty::of(share));
        }
    }
    Ok(())
}

/// Recomputes one row: amount from price × quantity, VAT and total.
/// The description, the code, the unit and the rate of the item are derived fields the platform
/// fills before ([`super::derived`]).
pub fn recalc_row(rates: &module_sdk_ledger::vat::VatRates, row: &mut Row) -> Result<()> {
    recalc_row_of(rates, row, false)
}

/// [`recalc_row`]; `price_change` — the row of an adjustment that changes the price: its volume is
/// the difference of two volumes, each rounded to kopecks, so of a fractional quantity it may be a
/// kopeck off the product: 0,125 кг × 218,37 = 27,30 and × 200,03 = 25,00 — 2,30, while
/// 0,125 × 18,34 = 2,29.
fn recalc_row_of(
    rates: &module_sdk_ledger::vat::VatRates,
    row: &mut Row,
    price_change: bool,
) -> Result<()> {
    let f = InvoiceRow::F;
    let qty = row_qty(row)?;
    if !row.blank_at(f.qty) {
        set(row, f.qty, qty);
    }
    let price = row.read_or_default(f.price)?;
    if qty.is_positive() && price.is_positive() {
        // While the price gives the volume of the primary document at its own precision
        // ([`InvoicePrice::gives`]), графа 10 keeps that volume. A volume that the price cannot
        // give is stale (the quantity or the price has changed) and becomes the product (ЗІР 101.16
        // № 38400: графа 10 = графа 6 × графа 7).
        let stored = row.read(f.amount)?.map(NetAmount::amount);
        // In a change of the nomenclature (код 104), the tax invoice row with «−» keeps its sign:
        // its quantity and price are those of the invoice row, and the volume is taken out (Порядок
        // № 1307 п. 23).
        let negative = stored.is_some_and(Amount::is_negative);
        let volume = qty.times(price);
        let kopeck = Amount::from_scaled(1);
        let by_difference = price_change && !qty.value().fract().is_zero();
        if stored.map(Amount::abs).is_none_or(|a| {
            !price.gives(a, qty.value()) && !(by_difference && (a - volume).abs() <= kopeck)
        }) {
            set(
                row,
                f.amount,
                NetAmount::from_amount(if negative { -volume } else { volume }),
            );
        }
    }
    let amount = NetAmount::from_amount(row_amount(row)?);
    // A code that is not a rate is the error of the field.
    let rate = row.read(f.vat_rate)?;
    let stored_vat = row.read(f.vat)?;
    // A row without a rate computes no VAT: the check of the row names the blank rate.
    let vat = match rate.filter(|r| r.is_taxed()) {
        Some(rate) => {
            let computed = rates.on_net(rate, amount).vat();
            match stored_vat {
                Some(v) if (v - computed).abs() <= tolerance() => v,
                Some(_) | None => computed,
            }
        }
        None => Amount::ZERO,
    };
    set(row, f.amount, amount);
    set(row, f.vat, vat);
    set(row, f.total, VatSplit::of_net(amount, vat).gross());
    Ok(())
}

/// The base and the VAT of the rows of a table: `(base without VAT, VAT, total)`.
pub fn row_totals(rows: &[Row]) -> Result<(Amount, Amount, Amount)> {
    let mut net = Amount::ZERO;
    let mut vat = Amount::ZERO;
    for r in rows {
        net += row_amount(r)?;
        vat += row_vat(r)?;
    }
    Ok((net, vat, net + vat))
}

/// The base and the VAT of the rows of a table per rate, in the order of the rate codes
/// ([`crate::domain::rows::sums_by_vat_rate`]): the movements of `vat.invoices`.
pub fn rate_sums(rows: &[Row]) -> Result<Vec<(VatRate, RateSums)>> {
    let f = InvoiceRow::F;
    let mut lines = Vec::with_capacity(rows.len());
    for r in rows {
        lines.push((r.read_req(f.vat_rate)?, row_amount(r)?, row_vat(r)?));
    }
    Ok(sums_by_vat_rate(lines))
}

/// Writes the totals of the rows of a document.
fn put_totals(doc: &mut Document, net: Amount, vat: Amount, total: Amount) {
    let t = InvoiceTotals::F;
    set(&mut doc.totals, t.amount, net);
    set(&mut doc.totals, t.vat, vat);
    set(&mut doc.totals, t.total, total);
}

/// Zeroes the change in an adjustment that corrects an error without a change of the compensation
/// (п. 192.1 абз. 6 ПКУ). The quantity and the price of a row still describe the corrected row of
/// the tax invoice; the change (the volume, the VAT and the amount with VAT of the row and of the
/// document) is zero.
pub fn zero_change_rows(doc: &mut Document) {
    let f = InvoiceRow::F;
    for row in doc.rows_mut(ROWS) {
        set(row, f.amount, NetAmount::from_amount(Amount::ZERO));
        set(row, f.vat, Amount::ZERO);
        set(row, f.total, GrossAmount::from_amount(Amount::ZERO));
    }
    put_totals(doc, Amount::ZERO, Amount::ZERO, Amount::ZERO);
}

/// Recalculates all rows and the totals (`amount`, `vat`, `total`) of a document.
pub fn recalc_document_rows(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
) -> Result<()> {
    let rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
    let price_change = doc.doc_type == TAX_ADJUSTMENT
        && doc.header.read(TaxAdjustmentHeader::F.reason)? == Some(AdjustmentReason::Price);
    for row in doc.rows_mut(ROWS) {
        recalc_row_of(&rates, row, price_change)?;
    }
    let (net, vat, total) = row_totals(doc.rows(ROWS))?;
    put_totals(doc, net, vat, total);
    Ok(())
}

/// Brings the VAT of the rows of each rate to the VAT of the total base of that rate.
///
/// Порядок № 1307 п. 16: «у рядках II–V зазначаються суми ПДВ, нараховані виходячи з обсягів
/// постачання, зазначених у рядках VI–VIII», so row III = row VI × 20 % (and likewise for 7 %, 14
/// %), not the sum of the row VAT amounts rounded to kopecks (графа 11 takes up to 6 decimals). The
/// rows keep their VAT in kopecks: the VAT of the rate is distributed over them by the largest
/// remainder, the rule of the documents of the supply ([`module_sdk_ledger::vat::math::by_lines`]).
/// Every row is its base × rate rounded down or up (within [`tolerance`]), and rows whose rounded
/// VATs already add up keep them. The totals stay the sums of the rows
/// (`engine.document_lines_equal_totals`). Call this before the totals are taken.
pub fn balance_vat_to_rate_totals(
    rates: &module_sdk_ledger::vat::VatRates,
    doc: &mut Document,
) -> Result<()> {
    let f = InvoiceRow::F;
    let mut idx = Vec::new();
    let mut lines: Vec<(&'static str, Amount)> = Vec::new();
    for (i, r) in doc.rows(ROWS).iter().enumerate() {
        let Some(rate) = r.read(f.vat_rate)? else {
            continue;
        };
        let amount = row_amount(r)?;
        if rate.is_taxed() && amount.is_positive() {
            idx.push(i);
            lines.push((rate.code(), amount));
        }
    }
    let vats = module_sdk_ledger::vat::math::by_lines(
        rates,
        module_sdk_ledger::vat::math::LinesBase::Net,
        &lines,
    );
    let rows = doc.rows_mut(ROWS);
    for ((i, (_, amount)), vat) in idx.into_iter().zip(lines).zip(vats) {
        if let Some(row) = rows.get_mut(i) {
            set(row, f.vat, vat);
            set(
                row,
                f.total,
                VatSplit::of_net(NetAmount::from_amount(amount), vat).gross(),
            );
        }
    }
    Ok(())
}

/// Recalculates the rows of an issued tax invoice and its totals: [`recalc_document_rows`] with the
/// VAT of each rate taken from the total base of the rate ([`balance_vat_to_rate_totals`]).
///
/// The kopecks that balancing adds to the VAT of the rows go into the total [`VAT_ROUNDING`]
/// (absent if there are none). An invoice whose liability was booked by the documents of the first
/// event posts them itself (`vat.tax_invoice::post`), so 641 stays equal to the invoices of the
/// declaration.
pub fn recalc_issued_invoice_rows(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
) -> Result<()> {
    let rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
    for row in doc.rows_mut(ROWS) {
        recalc_row(&rates, row)?;
    }
    let (_, before, _) = row_totals(doc.rows(ROWS))?;
    // Balances only the invoices whose rows are the base × rate by construction: the conditional
    // supplies of п. 198.5 ПКУ (types 08 and 13, the cost of the goods × rate). The rows of an
    // invoice on a payment or a shipment come from the gross amount (ПДВ = сума з ПДВ / 6), and row
    // I must stay the sum received or shipped, so moving a kopeck of VAT there would break it
    // **(unverified)**: whether such invoices must take rows III–V from the base too (then the base
    // moves instead).
    let reason = doc.header.read(TaxInvoiceHeader::F.reason_type)?;
    if matches!(
        reason,
        Some(ReasonType::NonBusinessUse | ReasonType::NotObjectSupplies)
    ) {
        balance_vat_to_rate_totals(&rates, doc)?;
    }
    let (net, vat, total) = row_totals(doc.rows(ROWS))?;
    put_totals(doc, net, vat, total);
    // A saved invoice keeps its balanced rows (each within the tolerance), so a later recalculation
    // changes nothing and keeps the kopecks found the first time.
    if vat != before {
        set(&mut doc.totals, InvoiceTotals::F.vat_rounding, vat - before);
    }
    Ok(())
}

/// Total of an issued tax invoice: the VAT the rows got from [`balance_vat_to_rate_totals`].
pub const VAT_ROUNDING: &str = InvoiceTotals::F.vat_rounding.name();

/// Row checks shared by all document types, on the rows of a document read as a draft
/// (`module_sdk_ledger::typed::DocDraft`: an incoming invoice or an adjustment passes the
/// [`InvoiceRow`] of its row, `line`). The paths are `goods[i].field`, and the texts read «Товари /
/// послуги, рядок N: …».
pub fn check_rows<'a>(
    rows: impl ExactSizeIterator<Item = &'a <InvoiceRow as FieldSet>::Draft>,
    errors: &mut Vec<FieldError>,
) {
    check_rows_of(rows, Change::Positive, errors);
}

/// What a row of a tax document holds: a positive volume, or no change at all (the rows of an
/// adjustment that corrects an error without a change of the compensation, п. 192.1 абз. 6 ПКУ).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Positive,
    Zero,
    /// The rows of a change of the nomenclature (code 104). Each row has its own sign: the row of
    /// the tax invoice «−», the new rows «+». The VAT of a row has the sign of its volume.
    Signed,
}

/// A row of a change of the nomenclature ([`Change::Signed`]): a volume other than zero and a VAT
/// of the same sign.
fn check_signs(i: usize, row: &<InvoiceRow as FieldSet>::Draft, errors: &mut Vec<FieldError>) {
    let (goods, f) = (InvoiceTables::F.goods, InvoiceRow::F);
    // A blank volume or VAT means there is none, so it counts as zero.
    let amount = match row.amount {
        Some(a) => a.amount(),
        None => Amount::ZERO,
    };
    let vat = match row.vat {
        Some(v) => v,
        None => Amount::ZERO,
    };
    if amount.is_zero() {
        errors.push(goods.row_error(
            i,
            f.amount,
            "обсяг рядка не може бути нульовим: рядок податкової накладної — зі знаком «−», новий рядок — зі знаком «+»",
        ));
    } else if (vat.is_negative() && amount.is_positive())
        || (vat.is_positive() && amount.is_negative())
    {
        errors.push(goods.row_error(
            i,
            f.vat,
            "ПДВ рядка має той самий знак, що й обсяг: рядок податкової накладної — обидва зі знаком «−», новий рядок — обидва зі знаком «+»",
        ));
    }
}

/// [`check_rows`] with the change the rows hold.
pub fn check_rows_of<'a>(
    rows: impl ExactSizeIterator<Item = &'a <InvoiceRow as FieldSet>::Draft>,
    change: Change,
    errors: &mut Vec<FieldError>,
) {
    let (goods, f) = (InvoiceTables::F.goods, InvoiceRow::F);
    if rows.len() == 0 {
        errors.push(FieldError::new(
            ROWS,
            "Додайте хоча б один рядок товарів або послуг",
        ));
    }
    for (i, row) in rows.enumerate() {
        if change == Change::Positive && !row.amount.is_some_and(NetAmount::is_positive) {
            errors.push(goods.row_error(i, f.amount, "обсяг постачання має бути більшим за нуль"));
        }
        if change == Change::Signed {
            check_signs(i, row, errors);
        }
        // A blank quantity means there is none (a service, or an amount without a quantity).
        if row.qty.is_some_and(InvoiceQty::is_negative) {
            errors.push(goods.row_error(i, f.qty, "кількість не може бути від'ємною"));
        } else if row.qty.is_some_and(|q| !q.fits_the_form()) {
            errors.push(goods.row_error(
                i,
                f.qty,
                format!(
                    "кількість — не більше {QTY_MAX_SCALE} знаків після коми (графа 6 податкової накладної)"
                ),
            ));
        }
        if row.price.is_some_and(|p| p.is_negative()) {
            errors.push(goods.row_error(i, f.price, "ціна не може бути від'ємною"));
        }
        if let Some(code) = row.uktzed.as_deref()
            && !code.trim().is_empty()
            && !code_is_well_formed(code)
        {
            errors.push(goods.row_error(
                i,
                f.uktzed,
                "код УКТ ЗЕД має містити 4–10 цифр, код ДКПП — групи цифр через крапку",
            ));
        }
        if row.item.is_none()
            && row
                .description
                .as_deref()
                .is_none_or(|d| d.trim().is_empty())
        {
            errors.push(goods.row_error(i, f.description, "вкажіть номенклатуру або опис"));
        }
        let rate = row.vat_rate;
        if rate == Some(VatRate::NotObject) {
            errors.push(goods.row_error(
                i,
                f.vat_rate,
                "операція не є об'єктом оподаткування ПДВ — до податкової накладної не включається (ст. 196, п. 201.1 ПКУ)",
            ));
        }
        if let Some(benefit) = row.benefit_code.as_deref().map(str::trim)
            && !benefit.is_empty()
        {
            if rate != Some(VatRate::Exempt) {
                errors.push(goods.row_error(
                    i,
                    f.benefit_code,
                    "код пільги вказують лише для операцій, звільнених від оподаткування (ставка «Без ПДВ»)",
                ));
            } else if !benefit.bytes().all(|b| b.is_ascii_digit()) {
                errors.push(goods.row_error(
                    i,
                    f.benefit_code,
                    "код пільги має містити лише цифри",
                ));
            } else if !module_sdk_ledger::vat::is_vat_benefit_code(benefit) {
                // The same benefit code from Довідник пільг goes into column 9 of the ПН and into
                // column 3 of table 2 of Д4.
                errors.push(goods.row_error(
                    i,
                    f.benefit_code,
                    module_sdk_ledger::vat::VAT_BENEFIT_CODE_TEXT,
                ));
            }
        }
    }
}

/// A mandatory detail of a row of a tax invoice or an adjustment calculation that the issuer fills
/// in for ЄРПН.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Requisite {
    /// The code of goods by УКТЗЕД or of services by ДКПП, a mandatory detail (п. 201.1 пп. «і»
    /// ПКУ; Порядок № 1307 п. 16 пп. 2: графа 3.1 for goods, 3.3 for services; the text of the
    /// Порядок was checked on zakon.rada.gov.ua, z0137-16, ред. 01.10.2024). ЄРПН rejects a
    /// document without it.
    ProductCode,
    /// The unit and its code (Порядок № 1307 п. 16 пп. 3). Not required for services and
    /// description-only rows without a quantity: it may be impossible to determine the quantity and
    /// unit of a service (unverified: whether these графи are mandatory for such services). Only a
    /// warning: the ЄРПН simulator does not reject a document for it.
    Unit,
}

impl Requisite {
    /// The catalogue code of the warning for a document that lacks this detail.
    pub fn notice(self) -> VatNotice {
        use VatNotice;
        match self {
            Requisite::ProductCode => VatNotice::ProductCodeMissing,
            Requisite::Unit => VatNotice::UnitMissing,
        }
    }

    /// Whether ЄРПН rejects a document without this detail.
    pub fn refused_by_erpn(self) -> bool {
        matches!(self, Requisite::ProductCode)
    }
}

/// A detail missing in a row (`row` is the index in [`ROWS`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Missing {
    pub row: usize,
    pub requisite: Requisite,
}

impl Missing {
    /// The row field that holds this detail.
    pub fn field(&self) -> String {
        let f = match self.requisite {
            Requisite::ProductCode => InvoiceRow::F.uktzed.name(),
            Requisite::Unit => InvoiceRow::F.unit.name(),
        };
        format!("{ROWS}[{}].{f}", self.row)
    }

    /// The shared text of the warning on the document and in the check of its file for ЄРПН.
    pub fn message(&self) -> String {
        let n = self.row + 1;
        match self.requisite {
            Requisite::ProductCode => format!(
                "Товари / послуги, рядок {n}: не зазначено код УКТ ЗЕД / ДКПП — ЄРПН відмовить у реєстрації (п. 201.1 ПКУ, Порядок № 1307). Заповніть код у рядку або в картці номенклатури"
            ),
            Requisite::Unit => format!(
                "Товари / послуги, рядок {n}: не зазначено одиницю виміру (графа 4 ПН, п. 16 пп. 3 Порядку № 1307). Заповніть її в рядку або в картці номенклатури"
            ),
        }
    }
}

/// Checks the codes of the rows of a tax invoice that the payer issues (пп. «і» п. 201.1 ПКУ,
/// Порядок № 1307 п. 16 пп. 2; [`crate::domain::rows::code_requirement`]): the code of the row or
/// of the card of its item, in full for an imported or an excise good. ЄРПН rejects a tax invoice
/// with an error in the УКТ ЗЕД code (п. 201.10 ПКУ), so it is an error before the registration. A
/// consolidated tax invoice by tax invoices (п. 16 Порядку № 1307) carries no codes.
pub fn check_codes<'a>(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    rows: impl Iterator<Item = &'a <InvoiceRow as FieldSet>::Draft>,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    use crate::domain::rows::{CodeBreach, FullCode, code_requirement};
    use crate::extensions::item::CardCode;

    let (goods, f) = (InvoiceTables::F.goods, InvoiceRow::F);
    for (i, row) in rows.enumerate() {
        let card = match row.item {
            Some(item) => ctx.catalog_item_opt(&item.id())?,
            None => None,
        };
        let card = card.as_ref();
        let card_code = match card {
            Some(c) => CardCode::of(c)?,
            None => CardCode::default(),
        };
        let own = row
            .uktzed
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_string);
        // A row and a card without a code are named by the warning about missing details.
        let Some(code) = own.or(card_code.code) else {
            continue;
        };
        let name = match card {
            Some(c) => c.name.clone(),
            None => String::new(),
        };
        let text = match code_requirement(&code, card_code.full) {
            None => continue,
            Some(CodeBreach::ShortDkpp) => format!(
                "код послуги за ДКПП — не менше ніж чотири перші цифри (пп. «і» п. 201.1 ПКУ). Зараз: {code}"
            ),
            Some(CodeBreach::Level) => format!(
                "код УКТ ЗЕД зазначається на рівні позиції, підпозиції, категорії чи підкатегорії — 4, 6, 8 або 10 знаків (п. 16 пп. 2 Порядку № 1307). Зараз: {code} ({} знаків)",
                code.len()
            ),
            Some(CodeBreach::NotFull(FullCode::Imported)) => format!(
                "товар «{name}» ввезений на митну територію України — код УКТ ЗЕД зазначається повністю, 10 знаків (пп. «і» п. 201.1 ПКУ). Зараз: {code}"
            ),
            Some(CodeBreach::NotFull(FullCode::Excise)) => format!(
                "«{name}» — підакцизний товар — код УКТ ЗЕД зазначається повністю, 10 знаків (пп. «і» п. 201.1 ПКУ). Зараз: {code}"
            ),
        };
        errors.push(goods.row_error(i, f.uktzed, text));
    }
    Ok(())
}

/// The mandatory details missing in the rows of a document that its issuer registers in ЄРПН (a tax
/// invoice, an adjustment calculation). This is the shared list behind the warnings of the document
/// ([`registration_warnings`]), the rejections of the ЄРПН simulator
/// ([`crate::invoices::registers::erpn::simulator`]) and the check of the J1201016 / J1201216 files
/// (`regforms.preview`). The code of a row is the one its file carries: the row's own code or that
/// of the item card ([`crate::invoices::regforms::codes_of`]).
pub fn missing_requisites(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<Missing>> {
    let mut out = Vec::new();
    // A consolidated tax invoice of п. 11 Порядку № 1307 (except type 13) has no codes and no units
    // (п. 16), and an adjustment to it repeats its rows (п. 21, 23).
    if rows_by_invoices(ctx, doc)? {
        return Ok(out);
    }
    // Neither has a tax invoice of type 15 (п. 15, 16), nor an adjustment to it.
    if of_excess(ctx, &doc.header)? {
        return Ok(out);
    }
    for (i, row) in doc.rows(ROWS).iter().enumerate() {
        let (uktzed, dkpp) = crate::invoices::regforms::codes_of(ctx, row)?;
        if uktzed.is_empty() && dkpp.is_empty() {
            out.push(Missing {
                row: i,
                requisite: Requisite::ProductCode,
            });
        }
        if row.blank_at(InvoiceRow::F.unit) && needs_unit(row)? {
            out.push(Missing {
                row: i,
                requisite: Requisite::Unit,
            });
        }
    }
    Ok(out)
}

/// Whether `header` is that of a tax invoice of type 15, drawn up for the excess of the taxable base
/// over the price of the supply (п. 188.1, 189 ПКУ), or of an adjustment to one (`taxInvoice`). «У
/// разі складання податкових накладних, особливості заповнення яких викладені у пункті 15 цього
/// Порядку, графи 3.1, 3.2.1, 3.2.2, 3.3, 4, 5, не заповнюються» (Порядок № 1307 п. 16); the
/// quantity and the price (графи 6, 7) stay obligatory. An adjustment repeats the row of the
/// invoice (п. 23).
pub fn of_excess(ctx: &dyn module_sdk_ledger::BoundedReads, header: &Row) -> Result<bool> {
    let excess = |h: &Row| -> Result<bool> {
        Ok(h.read(TaxInvoiceHeader::F.reason_type)? == Some(ReasonType::MinBase))
    };
    if excess(header)? {
        return Ok(true);
    }
    match header.read(TaxAdjustmentHeader::F.tax_invoice)? {
        Some(ti) => match ctx.document_opt(&ti.id())? {
            Some(invoice) => excess(&invoice.header),
            None => Ok(false),
        },
        None => Ok(false),
    }
}

/// What графа 2 of a tax invoice of type 15 also says: «у цій графі також зазначається "перевищення
/// бази оподаткування, визначеної відповідно до статей 188 і 189 Податкового кодексу України, над
/// фактичною ціною постачання"» (Порядок № 1307 п. 16 пп. 1).
pub const EXCESS_WORDS: &str = "перевищення бази оподаткування, визначеної відповідно до статей 188 і 189 Податкового кодексу України, над фактичною ціною постачання";

/// Графа 2 of a tax invoice of type 15 for the goods `name`.
pub fn excess_description(name: &str) -> String {
    format!("{name}, {EXCESS_WORDS}")
}

/// The row whose goods the columns 3.1–3.3, 4 and 5 of a file describe. In a document
/// [`of_excess`] these columns are blank: the card of the item does not fill them. A row that bears
/// a code of its own (drawn up by an earlier version, or typed) is given as it is, for ЄРПН may
/// already have it so.
pub fn goods_columns(of_excess: bool, row: &Row) -> std::borrow::Cow<'_, Row> {
    let f = InvoiceRow::F;
    if !of_excess || !row.blank_at(f.uktzed) {
        return std::borrow::Cow::Borrowed(row);
    }
    let mut blank = row.clone();
    blank.unset(f.item);
    blank.unset(f.unit);
    std::borrow::Cow::Owned(blank)
}

/// Whether the rows of a tax invoice, or of the adjustment to one (`taxInvoice`), are those of a
/// consolidated tax invoice of п. 11 Порядку № 1307 other than type 13
/// ([`crate::model::reasons::consolidated_by_invoices`]). Such rows are the dates and numbers of
/// the invoices on which the liabilities are charged, without codes, units, quantities and prices
/// (п. 16). An adjustment is drawn up «аналогічно» and repeats the rows of the invoice (п. 21, 23).
pub fn rows_by_invoices(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    if doc.doc_type == crate::invoices::documents::TAX_ADJUSTMENT {
        let ti = crate::invoices::documents::tax_adjustment::TaxAdjustmentHeader::F.tax_invoice;
        return Ok(match doc.header.read(ti)? {
            Some(r) => match ctx.document_opt(&r.id())? {
                Some(i) => consolidated_rows(&i)?,
                None => false,
            },
            None => false,
        });
    }
    consolidated_rows(doc)
}

/// [`crate::model::reasons::by_invoices`] of a tax invoice.
fn consolidated_rows(doc: &Document) -> Result<bool> {
    let h = TaxInvoiceHeader::read_draft(&doc.header).strict()?;
    Ok(crate::model::reasons::by_invoices(
        h.consolidated,
        h.reason_type,
    ))
}

/// Warnings about the rows of a document that its issuer registers in ЄРПН (a tax invoice, an
/// adjustment calculation): details without which the register rejects the document
/// ([`missing_requisites`]). They do not block saving or posting (the code can be filled in before
/// submission), but the accountant sees them on save and on posting, not only after «Надіслати в
/// ЄРПН».
pub fn registration_warnings(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<Notice>> {
    Ok(missing_requisites(ctx, doc)?
        .into_iter()
        .map(|m| {
            Notice::on(
                m.requisite.notice(),
                FieldError::new(m.field(), m.message()),
            )
        })
        .collect())
}

/// Warns about the codes of the VAT benefits of the exempt rows of a tax invoice: a row without a
/// code, or a code that the handbooks of the ДПС in force on its date do not admit (Порядок № 1307,
/// п. 16 пп. 7: графа 9 holds «код відповідної пільги … згідно з Довідниками податкових пільг …,
/// які затверджені ДПС станом на дату складання податкової накладної»;
/// [`crate::model::benefit_codes::handbook_warning`]). Such a code is not in them, or its benefit
/// by them does not apply on the date. The code is that of the row, otherwise of the contract,
/// otherwise of the item card ([`benefit_code_of`]): the one графа 9 and Д4 carry. A warning, not
/// an error: the norm does not say whether ЄРПН rejects such a code (п. 201.1 ПКУ does not name the
/// code among the mandatory details), and a handbook newer than the built-in one may have it.
pub fn benefit_code_warnings(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    for (i, row) in doc.rows(ROWS).iter().enumerate() {
        if row.read(InvoiceRow::F.vat_rate)? != Some(VatRate::Exempt) {
            continue;
        }
        let Some(code) = benefit_code_of(ctx, doc, row)? else {
            // In an exempt row, графа 9 bears the code of the benefit (Порядок № 1307, п. 16
            // пп. 7). The tax invoice itself says so, not only the check of its file.
            out.push(Notice::on(
                VatNotice::BenefitCodeMissing,
                FieldError::new(
                    format!("{ROWS}[{i}].{}", InvoiceRow::F.benefit_code.name()),
                    format!(
                        "Товари / послуги, рядок {}: операція звільнена від оподаткування, а коду пільги немає ні в рядку, ні в договорі, ні в картці номенклатури — у графі 9 ПН зазначається код пільги з Довідника податкових пільг ДПС, а пільги, якої в довідниках ще немає, — умовний код 99999999 (Порядок № 1307, п. 16 пп. 7)",
                        i + 1
                    ),
                ),
            ));
            continue;
        };
        if let Some(w) = crate::model::benefit_codes::handbook_warning(ctx, doc.date, &code)? {
            out.push(Notice::on(
                VatNotice::BenefitCodeNotInHandbook,
                FieldError::new(
                    format!("{ROWS}[{i}].{}", InvoiceRow::F.benefit_code.name()),
                    format!("Товари / послуги, рядок {}: {w}", i + 1),
                ),
            ));
        }
    }

    let norm = TaxInvoiceHeader::F.benefit_norm;
    if names_exemption_norm(ctx, doc)? && exemption_norm(ctx, doc)?.is_none() {
        out.push(Notice::on(
            VatNotice::BenefitNormMissing,
            norm.error(
                "Пільги з умовним кодом 99999999 немає в довідниках ДПС, тож у податковій накладній зазначають норму, за якою операцію звільнено від ПДВ (Порядок № 1307, п. 16 пп. 7) — заповніть «Норма звільнення від ПДВ» або «Підстава звільнення від ПДВ» у договорі",
            ),
        ));
    }
    Ok(out)
}

/// Warns about rows of a tax invoice without the quantity or the price: both are mandatory details
/// of a tax invoice (ПКУ п. 201.1 пп. «е»: «опис (номенклатура) товарів/послуг та їх кількість,
/// обсяг», «є»: «ціна постачання без урахування податку»; Порядок № 1307 п. 16 пп. 4, 5: графи 6,
/// 7). The Порядок has no exception for a tax invoice on a prepayment. When the contract or the
/// invoice for payment names the goods, their quantity and price, the tax invoice on the advance
/// states the part of the future supply that the advance pays for (a tax invoice without them
/// leaves графи 7–10 of its adjustments empty). A warning, not an error: an advance without a known
/// supply has nothing to state. Not for a consolidated tax invoice (its rows are the dates and
/// numbers of the invoices, п. 11 Порядку) and not for rows without an amount.
pub fn quantity_price_warnings(doc: &Document) -> Result<Vec<Notice>> {
    if consolidated_rows(doc)? {
        return Ok(Vec::new());
    }
    // saturate(input): `quantity_price_warnings` reads the input of a form, a card or a draft
    // before it is saved, and the generic check on save names a malformed field
    let h = TaxInvoiceHeader::read_draft(&doc.header).value;
    let advance = h.first_event == Some(FirstEvent::Payment);
    let f = InvoiceRow::F;
    let mut out = Vec::new();
    for (i, row) in doc.rows(ROWS).iter().enumerate() {
        if row.read(f.amount)?.is_none_or(NetAmount::is_zero) {
            continue;
        }
        let no_qty = !row_qty(row)?.is_positive();
        let no_price = !row.read(f.price)?.is_some_and(|p| p.is_positive());
        if !no_qty && !no_price {
            continue;
        }
        let n = i + 1;
        let what = match (no_qty, no_price) {
            (true, true) => "кількість і ціну постачання без ПДВ",
            (true, false) => "кількість (обсяг) постачання",
            _ => "ціну постачання без ПДВ",
        };
        let tail = if h.reason_type == Some(ReasonType::MinBase) {
            " У ПН типу 15 кількість — та сама, що в постачанні, а ціна — перевищення бази на одиницю: обсяг без ПДВ / кількість."
        } else if advance {
            " Для ПН на аванс зазначте частку майбутньої поставки за договором або рахунком: кількість = обсяг без ПДВ / ціна без ПДВ; якщо товар і ціна ще невідомі, рядок лишається без них."
        } else {
            ""
        };
        out.push(Notice::on(
            VatNotice::QuantityPriceMissing,
            FieldError::new(
                format!(
                    "{ROWS}[{i}].{}",
                    if no_qty { f.qty.name() } else { f.price.name() }
                ),
                format!(
                    "Товари / послуги, рядок {n}: не зазначено {what} — обов'язкові реквізити податкової накладної (пп. «е», «є» п. 201.1 ПКУ; графи 6, 7 — п. 16 Порядку № 1307). Без них розрахунок коригування до цієї ПН не матиме кількості й ціни.{tail}"
                ),
            ),
        ));
    }
    Ok(out)
}

/// Whether a row must state its unit: a row of an item, goods or a service («до граф 4 та 5 - одиниця
/// виміру товарів/послуг», п. 16 пп. 3 Порядку № 1307), or a description-only row with a quantity.
fn needs_unit(row: &Row) -> Result<bool> {
    match row.read(InvoiceRow::F.item)? {
        Some(_) => Ok(true),
        None => row_qty(row).map(InvoiceQty::is_positive),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use module_sdk_ledger::testing::{TestApp, amount};

    fn row(v: Value) -> Row {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn recalc_amount_vat_total() {
        let t = TestApp::new();
        t.read(|_ctx| {
            // 3 × 33.3333 = 99.9999 → 100.00; VAT 20% = 20.00
            let mut r = row(json!({"qty": "3", "price": "33.3333", "vatRate": "20"}));
            recalc_row(
                &module_sdk_ledger::testing::vat_rates_on(module_sdk_ledger::kernel::date!(
                    2026, 1, 1
                )),
                &mut r,
            )?;
            assert_eq!(
                r.read(InvoiceRow::F.amount)?
                    .map(NetAmount::amount)
                    .unwrap_or_default(),
                amount("100")
            );
            assert_eq!(r.read(InvoiceRow::F.vat)?.unwrap_or_default(), amount("20"));
            assert_eq!(
                r.read(InvoiceRow::F.total)?
                    .map(GrossAmount::amount)
                    .unwrap_or_default(),
                amount("120")
            );
            // A generated split within one kopeck is kept: net 0.02 + VAT 0.01 = gross 0.03.
            let mut r = row(json!({"amount": "0.02", "vat": "0.01", "vatRate": "20"}));
            recalc_row(
                &module_sdk_ledger::testing::vat_rates_on(module_sdk_ledger::kernel::date!(
                    2026, 1, 1
                )),
                &mut r,
            )?;
            assert_eq!(
                r.read(InvoiceRow::F.vat)?.unwrap_or_default(),
                amount("0.01")
            );
            assert_eq!(
                r.read(InvoiceRow::F.total)?
                    .map(GrossAmount::amount)
                    .unwrap_or_default(),
                amount("0.03")
            );
            // A stale VAT (amount changed) is recomputed: 500 × 20% = 100.00.
            let mut r = row(json!({"amount": "500", "vat": "200", "vatRate": "20"}));
            recalc_row(
                &module_sdk_ledger::testing::vat_rates_on(module_sdk_ledger::kernel::date!(
                    2026, 1, 1
                )),
                &mut r,
            )?;
            assert_eq!(
                r.read(InvoiceRow::F.vat)?.unwrap_or_default(),
                amount("100")
            );
            // A changed quantity overrides a stale amount: 2 × 10 = 20.00; 7% = 1.40.
            let mut r = row(json!({"qty": "2", "price": "10", "amount": "100", "vatRate": "7"}));
            recalc_row(
                &module_sdk_ledger::testing::vat_rates_on(module_sdk_ledger::kernel::date!(
                    2026, 1, 1
                )),
                &mut r,
            )?;
            assert_eq!(
                r.read(InvoiceRow::F.amount)?
                    .map(NetAmount::amount)
                    .unwrap_or_default(),
                amount("20")
            );
            assert_eq!(
                r.read(InvoiceRow::F.vat)?.unwrap_or_default(),
                amount("1.40")
            );
            // Exempt rows carry no VAT even if a value was typed.
            let mut r = row(json!({"amount": "100", "vat": "20", "vatRate": "EXEMPT"}));
            recalc_row(
                &module_sdk_ledger::testing::vat_rates_on(module_sdk_ledger::kernel::date!(
                    2026, 1, 1
                )),
                &mut r,
            )?;
            assert_eq!(r.read(InvoiceRow::F.vat)?.unwrap_or_default(), Amount::ZERO);
            assert_eq!(
                r.read(InvoiceRow::F.total)?
                    .map(GrossAmount::amount)
                    .unwrap_or_default(),
                amount("100")
            );
            Ok(())
        });
    }
}
