//! Shared data builders of the trade print forms: printed lines of goods and services with amounts
//! without VAT, the lines table, VAT totals, contracts, references to base documents and party
//! details.

use crate::documents::common;
use crate::documents::common::TradeHeader;
use crate::documents::model::{ContractCurrencyFields, LineFields, TradeTotals};
use crate::documents::purchase_receipt::PurchaseReceiptHeader;
use crate::documents::sales_invoice::SalesInvoiceHeader;
use module_sdk_ledger::core_catalogs::{
    ContractData, ItemData, UnitData, VAT_NOT_OBJECT, VAT_ZERO_EXPORT, WarehouseData,
};
use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::kinds::CounterpartyBranch;
use module_sdk_ledger::people::Signatory;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Col, Table},
};
use module_sdk_ledger::print::{format, lang, words};
use module_sdk_ledger::settlements::main_contract;
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::typed::{FieldId, TypedRow};

use crate::documents::codes;
use module_sdk_ledger::kernel::{CurAmount, Currency, FxRate};

use crate::documents::common::{GOODS, SERVICES, UAH, VatMode};

/// One printed line: amounts without VAT.
#[derive(Debug, Clone)]
pub(crate) struct PrintLine {
    pub name: String,
    pub unit: String,
    pub qty: Qty,
    /// Price without VAT (for prices with VAT: the net amount divided by the quantity).
    pub price: Price,
    pub net: Amount,
    pub vat: Amount,
    pub total: Amount,
    /// VAT rate code (`20`, `7`, `0`, `exempt`).
    pub rate: String,
    /// The English names of the item and of its unit (empty: the Ukrainian ones are used).
    pub name_en: String,
    pub unit_en: String,
}

/// The amount of a header field as a form prints it: a blank one of a draft prints zero, as the
/// screen form shows it.
pub(crate) fn printed_amount(doc: &Document, field: FieldId<Amount, impl Sized>) -> Result<Amount> {
    // saturate: a blank amount prints zero (the doc above)
    Ok(doc.header.read(field)?.unwrap_or(Amount::ZERO))
}

/// The text of a header field as a form prints it, without spaces at the ends: a blank one of a
/// draft prints blank.
pub(crate) fn printed_text(doc: &Document, field: FieldId<String, impl Sized>) -> Result<String> {
    let text = doc.header.read(field)?;
    Ok(text
        .as_deref()
        .map(str::trim)
        .map_or_else(String::new, str::to_string))
}

/// Name and unit of an item.
pub(crate) fn item_name_unit(ctx: &PrintCtx<'_>, item: Option<Id>) -> Result<(String, String)> {
    let Some(id) = item else {
        return Ok((String::new(), String::new()));
    };
    let item = ctx.catalog_item(&id)?;
    let unit = match item.data.read(ItemData::F.unit)? {
        Some(u) => ctx.repr(&u.id().to_string())?,
        None => String::new(),
    };
    Ok((item.name, unit))
}

/// The English names of an item and its unit: `nameEn` of the cards; a seeded unit
/// without one by its code (`pcs`, `kg`, `l`, `service`).
pub(crate) fn item_names_en(ctx: &PrintCtx<'_>, item: Option<Id>) -> Result<(String, String)> {
    let Some(id) = item else {
        return Ok((String::new(), String::new()));
    };
    let item = ctx.catalog_item(&id)?;
    let unit = match item.data.read(ItemData::F.unit)? {
        Some(u) => match ctx.catalog_item_opt(&u.id())? {
            Some(u) => {
                // saturate: a unit without an English name gives blank; its code is tried right
                // below
                let en = u.data.read(UnitData::F.name_en)?.unwrap_or_default();
                let en = en.trim().to_string();
                if en.is_empty() {
                    match u.code.as_str() {
                        "pcs" | "kg" | "l" | "service" => u.code.clone(),
                        _ => String::new(),
                    }
                } else {
                    en
                }
            }
            None => String::new(),
        },
        None => String::new(),
    };
    // saturate: an item without the English name prints none
    let name_en = item.data.read(ItemData::F.name_en)?.unwrap_or_default();
    Ok((name_en.trim().to_string(), unit))
}

/// A row of a goods / services table (fields of `docs::line_fields`).
pub(crate) fn read_line(ctx: &PrintCtx<'_>, row: &Row, mode: VatMode) -> Result<PrintLine> {
    let item = row.get_id("item")?;
    let (name, unit) = item_name_unit(ctx, item)?;
    let (name_en, unit_en) = if ctx.language().has_en() {
        item_names_en(ctx, item)?
    } else {
        (String::new(), String::new())
    };
    let qty = row.get_qty("qty")?;
    let total = row.get_amount("total")?;
    let vat = row.get_amount("vat")?;
    let net = total - vat;
    let price = if mode == VatMode::Included && !vat.is_zero() {
        // saturate: a line of zero quantity prints no unit price (zero)
        net.unit_price(qty).unwrap_or_default()
    } else {
        row.get_price("price")?
    };
    Ok(PrintLine {
        name,
        unit,
        qty,
        price,
        net,
        vat,
        total,
        rate: row.text_at(LineFields::F.vat_rate)?,
        name_en,
        unit_en,
    })
}

/// Lines of the given tables of a document, in table order.
pub(crate) fn read_tables(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    tables: &[&str],
    mode: VatMode,
) -> Result<Vec<PrintLine>> {
    let mut lines = Vec::new();
    for table in tables {
        for row in doc.rows(table) {
            lines.push(read_line(ctx, row, mode)?);
        }
    }
    Ok(lines)
}

/// Sums of printed lines, in the currency of the document (of its contract).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sums {
    pub net: Amount,
    pub vat: Amount,
    pub total: Amount,
    pub currency: Currency,
}

impl Sums {
    pub fn of(lines: &[PrintLine], currency: Currency) -> Self {
        let mut s = Sums {
            net: Amount::ZERO,
            vat: Amount::ZERO,
            total: Amount::ZERO,
            currency,
        };
        for l in lines {
            s.net += l.net;
            s.vat += l.vat;
            s.total += l.total;
        }
        s
    }

    /// The total with VAT in the document currency.
    pub fn total_cur(&self) -> CurAmount {
        CurAmount::new(self.total, self.currency)
    }

    /// The VAT in the document currency.
    pub fn vat_cur(&self) -> CurAmount {
        CurAmount::new(self.vat, self.currency)
    }
}

/// `, USD` after column titles of a foreign-currency document (nothing for hryvnias).
pub(crate) fn currency_suffix(currency: Currency) -> String {
    if currency.is_uah() {
        String::new()
    } else {
        format!(", {currency}")
    }
}

/// The lines table «№, Товар (робота, послуга), Од. вим., Кількість, Ціна, Сума»: prices and
/// amounts without VAT for documents with VAT.
pub(crate) fn lines_table(
    lines: &[PrintLine],
    name_title: &str,
    with_vat: bool,
    currency: Currency,
) -> Table {
    lines_table_in(
        PrintLanguage::Uk,
        lines,
        (name_title, ""),
        with_vat,
        currency,
    )
}

/// [`lines_table`] in the language `l`: the column titles, and the item and unit names in English
/// (`nameEn`) under the Ukrainian ones in a bilingual form. `name_title` is (Ukrainian, English).
pub(crate) fn lines_table_in(
    l: PrintLanguage,
    lines: &[PrintLine],
    name_title: (&str, &str),
    with_vat: bool,
    currency: Currency,
) -> Table {
    let cur = currency_suffix(currency);
    let (price_title, sum_title) = if with_vat {
        (
            lang::t(
                l,
                &format!("Ціна без ПДВ{cur}"),
                &format!("Price excl. VAT{cur}"),
            ),
            lang::t(
                l,
                &format!("Сума без ПДВ{cur}"),
                &format!("Amount excl. VAT{cur}"),
            ),
        )
    } else {
        (
            lang::t(l, &format!("Ціна{cur}"), &format!("Price{cur}")),
            lang::t(l, &format!("Сума{cur}"), &format!("Amount{cur}")),
        )
    };
    let mut table = Table::new(vec![
        Col::center("№"),
        Col::text(&lang::t(l, name_title.0, name_title.1), 1),
        Col::center(&lang::t(l, "Од. вим.", "Unit")),
        Col::number(&lang::t(l, "Кількість", "Quantity")),
        Col::number(&price_title),
        Col::number(&sum_title),
    ]);
    for (i, line) in lines.iter().enumerate() {
        let l_ = l;
        let l = line;
        table.row(vec![
            (i + 1).to_string(),
            lang::lines(l_, &l.name, &l.name_en),
            lang::lines(l_, &l.unit, &l.unit_en),
            lang::qty(l_, l.qty),
            lang::price(l_, l.price),
            lang::amount(l_, l.net),
        ]);
    }
    table.fit_width(data::PORTRAIT_WIDTH_MM);
    table
}

/// `ПДВ 20%` when every line with VAT has the same rate, else `ПДВ`.
pub(crate) fn vat_label(lines: &[PrintLine]) -> String {
    let mut rates: Vec<&str> = lines
        .iter()
        .filter(|l| !l.vat.is_zero())
        .map(|l| l.rate.as_str())
        .collect();
    rates.sort_unstable();
    rates.dedup();
    match rates.as_slice() {
        [one] => format!("ПДВ {one}%"),
        // An export of goods has every line at the zero rate (пп. 195.1.1 ПКУ).
        [] if !lines.is_empty() && lines.iter().all(|l| l.rate == VAT_ZERO_EXPORT) => {
            "ПДВ 0% (експорт)".to_string()
        }
        _ => "ПДВ".to_string(),
    }
}

/// The single rate of the lines with VAT (`"20"`), `0_export` for an export at the zero rate, or
/// `""` for several rates: the rate of the VAT clause (`module_sdk_ledger::vat::vat_clause`).
pub(crate) fn single_rate(lines: &[PrintLine]) -> String {
    let mut rates: Vec<&str> = lines
        .iter()
        .filter(|l| !l.vat.is_zero())
        .map(|l| l.rate.as_str())
        .collect();
    rates.sort_unstable();
    rates.dedup();
    match rates.as_slice() {
        [one] => (*one).to_string(),
        [] if !lines.is_empty() && lines.iter().all(|l| l.rate == VAT_ZERO_EXPORT) => {
            VAT_ZERO_EXPORT.to_string()
        }
        _ => String::new(),
    }
}

/// Totals under the lines table in the language `l`: without VAT, VAT and with VAT, or a single
/// «Усього» line.
pub(crate) fn totals_in(
    l: PrintLanguage,
    lines: &[PrintLine],
    sums: Sums,
    with_vat: bool,
) -> Value {
    if with_vat {
        let vat = vat_label(lines);
        let vat_en = vat.replace("ПДВ", "VAT").replace("(експорт)", "(export)");
        json!([
            [
                lang::t(l, "Разом без ПДВ", "Total excl. VAT"),
                lang::amount(l, sums.net)
            ],
            [lang::t(l, &vat, &vat_en), lang::amount(l, sums.vat)],
            [
                lang::t(l, "Усього з ПДВ", "Total incl. VAT"),
                lang::amount(l, sums.total)
            ],
        ])
    } else {
        json!([[lang::t(l, "Усього", "Total"), lang::amount(l, sums.total)]])
    }
}

/// The rows «Курс НБУ» and «Усього, грн» under the totals of a document in the currency of its
/// contract; nothing for a hryvnia document, or for a draft without a rate. The accounting is kept
/// in hryvnias (Закон № 996-XIV, ст. 5), so the primary document shows the value it is recorded at:
/// the hryvnias of the document's own posting. A part covered by an advance is recorded at the rate
/// of the advance (НП(С)БО 21 п. 6), so the total can differ from the rate of the date × the total;
/// it is then named «за даними обліку». `recorded` is the hryvnias of `sums`: of the whole document
/// ([`document_hryvnias`]) or of the tables the form prints ([`hryvnias_of_table`]).
pub(crate) fn add_hryvnias(
    ctx: &PrintCtx<'_>,
    l: PrintLanguage,
    doc: &Document,
    sums: Sums,
    recorded: Option<Amount>,
    totals: &mut Value,
) -> Result<()> {
    let Some(rows) = totals.as_array_mut() else {
        return Ok(());
    };
    if sums.currency.is_uah() {
        return Ok(());
    }
    // An adjustment keeps no rate in its header.
    let rate = match doc.header.read(ContractCurrencyFields::F.currency_rate)? {
        Some(rate) => Some(rate),
        None => ctx.read().rate_opt(sums.currency.as_str(), doc.date)?,
    };
    let (Some(rate), Some(hryvnias)) = (rate, recorded) else {
        return Ok(());
    };
    let at_rate = FxRate::entered(sums.currency, rate)
        .map_err(|e| Error::validation(e.to_string()))?
        .convert(sums.total_cur())?;

    let (date, currency) = (format::date(doc.date), sums.currency);
    rows.push(json!([
        lang::t(
            l,
            &format!("Курс НБУ на {date}, грн/{currency}"),
            &format!("NBU rate on {date}, UAH/{currency}"),
        ),
        lang::rate(l, rate)
    ]));
    let label = if hryvnias == at_rate {
        lang::t(l, "Усього, грн", "Total, UAH")
    } else {
        lang::t(l, "Усього за даними обліку, грн", "Total as recorded, UAH")
    };
    rows.push(json!([label, lang::amount(l, hryvnias)]));
    Ok(())
}

/// The hryvnias a document in a foreign currency is recorded at.
pub(crate) fn document_hryvnias(doc: &Document) -> Result<Option<Amount>> {
    doc.totals.read(TradeTotals::F.total_uah)
}

/// The part of [`document_hryvnias`] that belongs to the rows of `table`, one of the `tables` of the
/// document: a form that prints only the services of a sale shows only their hryvnias. The rows
/// share the hryvnias as the posting shares them (`fx::DocumentValuation::rows`: by their amounts
/// in the currency, across all the tables in their order), so the form and the entries agree to the
/// kopeck.
pub(crate) fn hryvnias_of_table(
    doc: &Document,
    tables: &[&str],
    table: &str,
    currency: Currency,
) -> Result<Option<Amount>> {
    let Some(whole) = document_hryvnias(doc)? else {
        return Ok(None);
    };
    let mut own = Vec::new();
    let mut weights = Vec::new();
    for name in tables {
        for row in doc.rows(name) {
            own.push(*name == table);
            weights.push(CurAmount::new(row.get_amount("total")?, currency));
        }
    }
    if weights.iter().all(|w| w.is_zero()) {
        return Ok(Some(Amount::ZERO));
    }
    let shares = Amount::allocate_by(whole, &weights)?;
    Ok(Some(
        shares
            .into_iter()
            .zip(own)
            .filter_map(|(share, own)| own.then_some(share))
            .sum(),
    ))
}

/// The totals of a goods or services document: [`totals_in`], and the hryvnias of a document in a
/// foreign currency ([`add_hryvnias`]).
pub(crate) fn document_totals(
    ctx: &PrintCtx<'_>,
    l: PrintLanguage,
    doc: &Document,
    lines: &[PrintLine],
    sums: Sums,
    with_vat: bool,
) -> Result<Value> {
    let mut totals = totals_in(l, lines, sums, with_vat);
    add_hryvnias(ctx, l, doc, sums, document_hryvnias(doc)?, &mut totals)?;
    Ok(totals)
}

/// The VAT line of a supply that is not an object of VAT: the place of supply of the services is
/// outside the customs territory of Ukraine (п. 186.3 ПКУ, ст. 196; modules/payroll/docs/help/26-diia-city.md
/// «Друковані форми»).
pub(crate) const NOT_OBJECT_TEXT: &str = "Без ПДВ (не є об'єктом оподаткування, п. 186.3 ПКУ)";

/// Whether every printed line is at the rate «Не є об'єктом оподаткування».
pub(crate) fn all_not_object(lines: &[PrintLine]) -> bool {
    !lines.is_empty() && lines.iter().all(|l| l.rate == VAT_NOT_OBJECT)
}

/// Whether the form prints VAT columns and totals: yes for a document with VAT, unless none of its
/// lines is an object of VAT; then there is no VAT to print, not even a zero one.
pub(crate) fn prints_vat(mode: VatMode, lines: &[PrintLine]) -> bool {
    mode != VatMode::None && !all_not_object(lines)
}

/// The VAT treatment of a printed trade document (`module_sdk_ledger::vat::vat_treatment`): the
/// seller is the supplier of a purchase, otherwise the organization.
pub(crate) fn vat_treatment_of(
    ctx: &ReadCtx<'_>,
    doc: &Document,
) -> Result<module_sdk_ledger::vat::Treatment> {
    module_sdk_ledger::vat::vat_treatment(
        ctx,
        doc,
        common::vat_side(ctx.app(), &doc.doc_type),
        "contract",
    )
}

/// The phrase for a document printed without VAT, by its cause
/// (`module_sdk_ledger::vat::no_vat_text`): «без ПДВ» for a seller who is not a VAT payer; «без ПДВ
/// (звільнено від оподаткування ПДВ, <basis>)» under a contract without VAT; «без ПДВ» when the
/// user chose the mode themselves.
pub(crate) fn no_vat_phrase(ctx: &ReadCtx<'_>, doc: &Document) -> Result<String> {
    Ok(
        module_sdk_ledger::vat::no_vat_text(&vat_treatment_of(ctx, doc)?)
            .unwrap_or_else(|| "без ПДВ".into()),
    )
}

/// Whether the forms of `org` show VAT: a payer on the date of the document (the party of a form
/// carries the status of that date).
pub(crate) fn shows_vat(org: &Party) -> bool {
    org.vat_payer
}

/// The phrase without VAT of a document of a purchase. The supplier's VAT that an organization who
/// is not a payer pays is in the cost of the goods (НП(С)БО 9 п. 9): the document holds no VAT, but
/// the supply is not «без ПДВ» and the waybill of the supplier names the tax, so the form says
/// nothing about VAT.
pub(crate) fn purchase_no_vat_phrase(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    org: &Party,
    supplier: Option<&Party>,
) -> Result<String> {
    if !shows_vat(org) && supplier.is_some_and(shows_vat) {
        return Ok(String::new());
    }
    no_vat_phrase(ctx, doc)
}

/// [`purchase_no_vat_phrase`] in English.
pub(crate) fn purchase_no_vat_phrase_en(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    org: &Party,
    supplier: Option<&Party>,
) -> Result<String> {
    if !shows_vat(org) && supplier.is_some_and(shows_vat) {
        return Ok(String::new());
    }
    no_vat_phrase_en(ctx, doc)
}

/// The VAT line of a supply that is not an object of VAT in English.
pub(crate) const NOT_OBJECT_TEXT_EN: &str =
    "Without VAT (not subject to VAT, paragraph 186.3 of the Tax Code of Ukraine)";

/// The phrase of a document printed without VAT in English ([`no_vat_phrase`]).
pub(crate) fn no_vat_phrase_en(ctx: &ReadCtx<'_>, doc: &Document) -> Result<String> {
    Ok(
        module_sdk_ledger::vat::no_vat_text_en(&vat_treatment_of(ctx, doc)?)
            .unwrap_or_else(|| "without VAT".into()),
    )
}

/// The VAT lines under the amount in words in the language `l` (Ukrainian, English), as
/// [`vat_words`]; `no_vat` holds the (Ukrainian, English) phrases for no VAT.
pub(crate) fn vat_words_in(
    l: PrintLanguage,
    lines: &[PrintLine],
    sums: Sums,
    with_vat: bool,
    no_vat: (&str, &str),
) -> Vec<String> {
    let (uk, en) = if all_not_object(lines) {
        (NOT_OBJECT_TEXT.to_string(), NOT_OBJECT_TEXT_EN.to_string())
    } else if with_vat {
        (
            words::vat_words(sums.vat_cur()),
            words::vat_words_en(sums.vat_cur()),
        )
    } else {
        (no_vat.0.to_string(), no_vat.1.to_string())
    };
    lang::paragraphs(l, uk, en)
}

/// The VAT line under the amount in words: «у т. ч. ПДВ: …», the phrase without VAT `no_vat`
/// ([`no_vat_phrase`]), or for supplies that are not an object of VAT [`NOT_OBJECT_TEXT`].
pub(crate) fn vat_words(lines: &[PrintLine], sums: Sums, with_vat: bool, no_vat: &str) -> String {
    if all_not_object(lines) {
        NOT_OBJECT_TEXT.to_string()
    } else if with_vat {
        words::vat_words(sums.vat_cur())
    } else {
        no_vat.to_string()
    }
}

/// Short currency name for texts: `грн` for hryvnias, the code otherwise (the customs
/// declaration, by the code of its contract).
pub(crate) fn currency_short(currency: &str) -> &str {
    if currency == UAH || currency.is_empty() {
        "грн"
    } else {
        currency
    }
}

/// The contract of the field `field` as printed: «Договір № … від …» by its number and date
/// (`engine::core_catalogs::contract_caption`), the name of a contract without a
/// number.
pub(crate) fn contract_text(ctx: &PrintCtx<'_>, doc: &Document, field: &str) -> Result<String> {
    let Some(id) = doc.header.get_id(field)? else {
        return Ok(String::new());
    };
    let item = ctx.catalog_item(&id)?;
    // «Основний договір» without a number and a date is no document to refer to
    if !main_contract::printed(&item)? {
        return Ok(String::new());
    }
    module_sdk_ledger::core_catalogs::contract_caption_of(&item)
}

/// The contract of the field `field` in English: «Contract No. FD-2026/01 dated
/// 20.12.2025» from its number and date, else its name.
pub(crate) fn contract_text_en(ctx: &PrintCtx<'_>, doc: &Document, field: &str) -> Result<String> {
    let Some(id) = doc.header.get_id(field)? else {
        return Ok(String::new());
    };
    let item = ctx.catalog_item(&id)?;
    if !main_contract::printed(&item)? {
        return Ok(String::new());
    }
    contract_item_en(&item)
}

/// The contract card in English: «Contract No. FD-2026/01 dated 20.12.2025» (its name, if it has no
/// number). With «Назва англійською» (`nameEn`), that name with the number and the date it does not
/// carry yet: «Service Agreement No. FD-2026/01 dated 20.12.2025», as the Ukrainian part prints
/// «Договір № … від …» ([`contract_text`]).
pub(crate) fn contract_item_en(item: &CatalogItem) -> Result<String> {
    let f = ContractData::F;
    // saturate: a contract card without a number prints none
    let number = item.data.read(f.number)?.unwrap_or_default();
    let number = number.trim();
    // saturate: a contract card without the English name prints the default text
    let name_en = item.data.read(f.name_en)?.unwrap_or_default();
    let name_en = name_en.trim();
    let date = item.data.read(f.date)?;
    let mut text = if !name_en.is_empty() {
        let mut t = name_en.to_string();
        let latin = lang::number_en(number);
        if !number.is_empty() && !t.contains(number) && !t.contains(&latin) {
            t.push_str(&format!(" No. {latin}"));
        }
        t
    } else if number.is_empty() {
        item.name.clone()
    } else {
        format!("Contract No. {}", lang::number_en(number))
    };
    if let Some(d) = date
        && !text.contains(" dated ")
    {
        text.push_str(&format!(" dated {}", format::date(d)));
    }
    Ok(text)
}

/// The contract in the language `l`: «Договір № … від …», «Contract No. … dated …» or both.
pub(crate) fn contract_text_in(
    l: PrintLanguage,
    ctx: &PrintCtx<'_>,
    doc: &Document,
    field: &str,
) -> Result<String> {
    let uk = if l.has_uk() {
        contract_text(ctx, doc, field)?
    } else {
        String::new()
    };
    let en = if l.has_en() {
        contract_text_en(ctx, doc, field)?
    } else {
        String::new()
    };
    Ok(lang::lines(l, &uk, &en))
}

/// The default language of a document's forms for its counterparty: «Мова документів» of the
/// contract in `contract_field`, else of the counterparty, else bilingual for a nonresident
/// (`module_sdk_ledger::print_party::document_language`).
pub(crate) fn document_language(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    contract_field: &str,
) -> Result<PrintLanguage> {
    module_sdk_ledger::print_party::document_language(
        ctx,
        doc.header.read(TradeHeader::F.counterparty)?,
        doc.header.get_id(contract_field)?.map(Ref::new),
    )
}

/// Currency of the contract in the field `field` (UAH without one).
pub(crate) fn contract_currency(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    field: &str,
) -> Result<Currency> {
    let Some(id) = doc.header.get_id(field)? else {
        return Ok(Currency::UAH);
    };
    module_sdk_ledger::fx::contract_currency_of(ctx, &id)
}

/// Details of the catalog item in the header field `field`, if set.
pub(crate) fn party_of(ctx: &PrintCtx<'_>, doc: &Document, field: &str) -> Result<Option<Party>> {
    let Some(id) = doc.header.get_id(field)? else {
        return Ok(None);
    };
    let branch = branch_of(ctx, doc)?;
    Ok(Some(ctx.party_with_branch(&id, branch, doc.date)?))
}

/// The branch of the buyer in the document, else in the sale it is entered «на підставі» (a return,
/// a change of the price).
fn branch_of(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Option<Ref<CounterpartyBranch>>> {
    let field = SalesInvoiceHeader::F.buyer_branch;
    if let Some(own) = doc.header.read(field)? {
        return Ok(Some(own));
    }
    match doc.based_on {
        Some(base) => ctx.document(&base)?.header.read(field),
        None => Ok(None),
    }
}

/// The payment term: the `dueDate` field, else the document date plus the payment days of the
/// contract (when there are any).
pub(crate) fn due_date(ctx: &PrintCtx<'_>, doc: &Document) -> Result<String> {
    if let Some(d) = doc.header.read(TradeHeader::F.due_date)? {
        return Ok(format::date(d));
    }
    let read: &ReadCtx<'_> = ctx;
    Ok(common::contract_due_date(read, doc)?
        .map(|(d, _)| format::date(d))
        // saturate: no date: the text names none
        .unwrap_or_default())
}

/// The name of a warehouse, if the document has goods, with its materially responsible person on
/// the date of the document (the employee record on the card).
pub(crate) fn warehouse_of(
    ctx: &PrintCtx<'_>,
    doc: &Document,
) -> Result<(String, Option<Signatory>)> {
    match doc.header.read(TradeHeader::F.warehouse)? {
        Some(w) => {
            let item = ctx.catalog_item(&w.id())?;
            let mvo = item.data_draft::<WarehouseData>().strict()?.responsible;
            Ok((
                item.name,
                module_sdk_ledger::people::signatory_of(ctx, mvo, doc.date)?,
            ))
        }
        None => Ok((String::new(), None)),
    }
}

/// The signature of a warehouse's materially responsible person for the role `role`: the position
/// on the date and the name from the person card.
pub(crate) fn storekeeper_signature(role: &str, responsible: Option<&Signatory>) -> Value {
    data::signatory_signature(role, responsible)
}

/// [`storekeeper_signature`] in the language `l`: the name in Latin letters by the official
/// transliteration (постанова КМУ № 55); a position without a known translation stays as typed.
pub(crate) fn storekeeper_signature_in(
    l: PrintLanguage,
    role: (&str, &str),
    responsible: Option<&Signatory>,
) -> Value {
    let role = lang::t(l, role.0, role.1);
    let Some(person) = responsible else {
        return storekeeper_signature(&role, None);
    };
    let name = person.signature();
    let latin = SignatoryName::of(&lang::number_en(name.as_str()));
    let position_en = match person.position.to_lowercase().as_str() {
        "комірник" => "Storekeeper",
        "завідувач складу" => "Warehouse manager",
        _ => "",
    };
    data::signature(
        &role,
        &lang::lines(l, &person.position, position_en),
        &lang::signatory(l, &name, &latin),
    )
}

/// Printed name of a document type in references («Підстава: Видаткова накладна № …»): the
/// title of its main print form for trade documents, the type label otherwise.
pub(crate) fn printed_type_name(ctx: &PrintCtx<'_>, doc_type: &str) -> String {
    match doc_type {
        codes::CUSTOMER_INVOICE => "Рахунок на оплату".to_string(),
        codes::SUPPLIER_INVOICE => "Рахунок постачальника".to_string(),
        codes::SALES_INVOICE => "Видаткова накладна".to_string(),
        codes::PURCHASE_RECEIPT => "Прибуткова накладна".to_string(),
        codes::CUSTOMER_RETURN | codes::SUPPLIER_RETURN => "Накладна на повернення".to_string(),
        codes::DEBT_OFFSET => "Акт взаємозаліку".to_string(),
        codes::SALES_ADJUSTMENT => "Акт коригування вартості поставки".to_string(),
        other => ctx
            .app()
            .document_meta(other)
            .map(|m| m.label.clone())
            .unwrap_or_else(|| other.to_string()),
    }
}

/// Whether the sale `doc` has services and no goods, so that its main form is the act of services.
pub(crate) fn services_only(doc: &Document) -> bool {
    doc.rows(GOODS).is_empty() && !doc.rows(SERVICES).is_empty()
}

/// `Видаткова накладна № РН-000001 від 10.03.2026` for a referenced document; a purchase
/// receipt also gets the number and date of the supplier's own document.
pub(crate) fn document_reference(ctx: &PrintCtx<'_>, id: &Id) -> Result<String> {
    let Some(doc) = ctx.document_opt(id)? else {
        return Ok(String::new());
    };
    // a sale of services only is printed as an act (`ServicesAct::preferred_for`): the reference
    // names the document the parties signed (ст. 9 ч. 2 Закону № 996-XIV)
    let name = if doc.doc_type == codes::SALES_INVOICE && services_only(&doc) {
        "Акт надання послуг".to_string()
    } else {
        printed_type_name(ctx, &doc.doc_type)
    };
    let mut text = data::document_caption(&name, &doc);
    if doc.doc_type == codes::PURCHASE_RECEIPT {
        let incoming = incoming_document(&doc)?;
        if !incoming.is_empty() {
            text.push_str(&format!(" (накладна постачальника {incoming})"));
        }
    }
    Ok(text)
}

/// [`document_reference`] in the language `l`: the Ukrainian name of the document, its English one
/// («Delivery Note No. RN-000001 dated 10.03.2026») or both. A document whose form has no English
/// name keeps the Ukrainian text.
pub(crate) fn document_reference_in(
    l: PrintLanguage,
    ctx: &PrintCtx<'_>,
    id: &Id,
) -> Result<String> {
    let uk = document_reference(ctx, id)?;
    if !l.has_en() {
        return Ok(uk);
    }
    let Some(doc) = ctx.document_opt(id)? else {
        return Ok(uk);
    };
    let name_en = match doc.doc_type.as_str() {
        codes::CUSTOMER_INVOICE => "Invoice",
        codes::SALES_INVOICE if services_only(&doc) => "Certificate of Completion",
        codes::SALES_INVOICE => "Delivery Note",
        codes::PURCHASE_RECEIPT => "Goods Receipt",
        codes::CUSTOMER_RETURN | codes::SUPPLIER_RETURN => "Return Note",
        _ => return Ok(uk),
    };
    Ok(lang::lines(l, &uk, &lang::caption_en(name_en, &doc)))
}

/// The supplier's own document of a purchase receipt: `№ 145 від 05.03.2026`.
pub(crate) fn incoming_document(doc: &Document) -> Result<String> {
    let h = PurchaseReceiptHeader::F;
    // saturate: a receipt without the supplier's number prints none
    let number = doc.header.read(h.supplier_number)?.unwrap_or_default();
    let date = doc.header.read(h.supplier_date)?;
    let mut text = String::new();
    if !number.trim().is_empty() {
        text.push_str(&format!("№ {}", number.trim()));
    }
    if let Some(d) = date {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&format!("від {}", format::date(d)));
    }
    Ok(text)
}

/// The signature of the organization's head for the role `role`: «Директор», or «Фізична особа —
/// підприємець» for an individual entrepreneur (`module_sdk_ledger::print::data::head_signature`; a
/// ФОП has no position of a director, ЦКУ ст. 50, 51) (unverified).
pub(crate) fn director_signature(role: &str, org: &Party) -> Value {
    data::head_signature(role, org)
}

/// The four signatures of a two-sided act (two columns: our side on the left, the
/// counterparty on the right): the heads, then the chief accountants. The counterparty signs by
/// hand (its lines stay blank). A side without a chief accountant (an individual entrepreneur,
/// [`lang::accountant_signature`]) gets blank lines instead of «Головний бухгалтер»; the row of the
/// accountants is left out when neither side has one.
/// The roles are (Ukrainian, English).
pub(crate) fn act_signatures_in(
    l: PrintLanguage,
    our_role: (&str, &str),
    org: &Party,
    their_role: (&str, &str),
    cp: &Party,
) -> Value {
    let ours = lang::head_signature(l, our_role.0, our_role.1, org);
    let theirs = lang::blank_signature(l, their_role.0, their_role.1);
    let our_accountant = lang::accountant_signature(l, "", "", org);
    let their_accountant = if data::is_entrepreneur(cp) {
        None
    } else {
        Some(data::signature(
            "",
            &lang::lines(l, "Головний бухгалтер", "Chief Accountant"),
            &SignatoryName::BLANK,
        ))
    };
    if our_accountant.is_none() && their_accountant.is_none() {
        return json!([ours, theirs]);
    }
    let blank = || data::signature("", "", &SignatoryName::BLANK);
    json!([
        ours,
        theirs,
        our_accountant.unwrap_or_else(blank),
        their_accountant.unwrap_or_else(blank),
    ])
}

/// Footnote of the signature marked with `*`.
pub(crate) const RESPONSIBLE_NOTE: &str =
    "* Відповідальний за здійснення господарської операції і правильність її оформлення";

/// [`RESPONSIBLE_NOTE`] in English.
pub(crate) const RESPONSIBLE_NOTE_EN: &str =
    "* Responsible for the business transaction and the correctness of its documentation";

/// The power-of-attorney line under the signature of the receiving party.
pub(crate) const POWER_OF_ATTORNEY: &str = "за довіреністю № ____________ від ____________________";

/// [`POWER_OF_ATTORNEY`] in English.
pub(crate) const POWER_OF_ATTORNEY_EN: &str =
    "under power of attorney No. ____________ dated ____________________";

/// «за договором поставки № П-1 від 15.12.2025» for the contract text «Договір поставки № П-1 від
/// 15.12.2025» (the leading word is not repeated); «за контрактом № E-7» for «Контракт № E-7»;
/// «за договором <text>» otherwise. Empty for an empty text.
pub(crate) fn under_contract(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }
    for (word, phrase) in [("Договір", "за договором"), ("Контракт", "за контрактом")]
    {
        if let Some(rest) = text.strip_prefix(word)
            && (rest.is_empty() || rest.starts_with(' '))
        {
            return format!("{phrase}{rest}");
        }
    }
    format!("за договором {text}")
}

#[cfg(test)]
mod tests {
    use super::{
        Party, PrintLanguage, act_signatures_in, data, director_signature, under_contract,
    };
    use serde_json::{Value, json};

    fn act_signatures(our_role: &str, org: &Party, their_role: &str, cp: &Party) -> Value {
        act_signatures_in(PrintLanguage::Uk, (our_role, ""), org, (their_role, ""), cp)
    }

    /// An organization: a ФОП (`signatory` «ФОП …», as `PrintCtx::organization_in` fills it)
    /// or a legal entity, with or without a chief accountant in the card.
    fn org(fop: bool, accountant: &str) -> Party {
        Party {
            kind: module_sdk_ledger::print::PartyKind::Organization,
            person: Some(if fop {
                module_sdk_ledger::print::PartyPerson::Entrepreneur
            } else {
                module_sdk_ledger::print::PartyPerson::Legal
            }),
            name: if fop {
                "ФОП Тестова Олена Іванівна"
            } else {
                "ТОВ «Приклад»"
            }
            .into(),
            director: "Тестова Олена Іванівна".into(),
            accountant: accountant.into(),
            // as `PrintCtx::organization_in` fills them
            director_name: module_sdk_ledger::kernel::SignatoryName::of("Тестова Олена Іванівна"),
            accountant_name: module_sdk_ledger::kernel::SignatoryName::of(accountant),
            signatory: if fop {
                "ФОП Олена ТЕСТОВА"
            } else {
                "Олена ТЕСТОВА"
            }
            .into(),
            ..Default::default()
        }
    }

    fn counterparty(kind: &str) -> Party {
        Party {
            kind: kind.into(),
            // Who the party is, as `PrintCtx::party` identifies it.
            person: Some(if kind == "FOP" {
                module_sdk_ledger::print::PartyPerson::Entrepreneur
            } else {
                module_sdk_ledger::print::PartyPerson::Legal
            }),
            ..Default::default()
        }
    }

    /// РН, рахунок і акт ФОП не підписує «Директор» і в рахунку немає рядка «Головний
    /// бухгалтер»: бухгалтера в картці ФОП немає.
    #[test]
    fn an_entrepreneur_signs_without_a_director_and_a_chief_accountant() {
        let fop = org(true, "");
        assert_eq!(
            director_signature("Від постачальника*", &fop),
            json!({"role": "Від постачальника*", "position": "Фізична особа — підприємець",
                   "name": "Олена ТЕСТОВА"})
        );
        assert_eq!(
            data::accountant_signature("Головний бухгалтер", &fop),
            json!(null)
        );
        // A ФОП with an accountant in the card keeps the line.
        assert_eq!(
            data::accountant_signature("", &org(true, "Шевченко Марія Петрівна")),
            json!({"role": "", "position": "Головний бухгалтер", "name": "Марія ШЕВЧЕНКО"})
        );
        // A legal entity: «Директор»; the accountant line is printed even when unknown (blank).
        let legal = org(false, "");
        assert_eq!(
            director_signature("Керівник", &legal)["position"],
            "Директор"
        );
        assert_eq!(
            data::accountant_signature("", &legal),
            json!({"role": "", "position": "Головний бухгалтер", "name": ""})
        );
    }

    #[test]
    fn two_sided_acts_of_an_entrepreneur() {
        let blank = json!({"role": "", "position": "", "name": ""});
        // A ФОП and a legal counterparty: blank lines on our side, and the counterparty's chief
        // accountant stays in its column.
        let s = act_signatures("Від ФОП", &org(true, ""), "Від ТОВ", &counterparty("LEGAL"));
        assert_eq!(s[0]["position"], "Фізична особа — підприємець");
        assert_eq!(s[1], json!({"role": "Від ТОВ", "position": "", "name": ""}));
        assert_eq!(s[2], blank);
        assert_eq!(s[3]["position"], "Головний бухгалтер");
        // Two entrepreneurs: no row of accountants at all.
        let s = act_signatures("Від ФОП", &org(true, ""), "Від ФОП 2", &counterparty("FOP"));
        assert_eq!(s.as_array().map(Vec::len), Some(2));
        // A legal entity and a ФОП counterparty: our chief accountant, and blank lines opposite.
        let s = act_signatures(
            "Від ТОВ",
            &org(false, "Шевченко Марія Петрівна"),
            "Від ФОП",
            &counterparty("FOP"),
        );
        assert_eq!(s[0]["position"], "Директор");
        assert_eq!(s[2]["name"], "Марія ШЕВЧЕНКО");
        assert_eq!(s[3], blank);
    }

    #[test]
    fn contract_phrases() {
        assert_eq!(
            under_contract("Договір поставки № П-1 від 15.12.2025"),
            "за договором поставки № П-1 від 15.12.2025"
        );
        assert_eq!(under_contract("Контракт № E-7"), "за контрактом № E-7");
        assert_eq!(
            under_contract("№ 12 від 01.02.2026"),
            "за договором № 12 від 01.02.2026"
        );
        assert_eq!(
            under_contract("Договірна ціна"),
            "за договором Договірна ціна"
        );
        assert_eq!(under_contract(""), "");
    }
}
