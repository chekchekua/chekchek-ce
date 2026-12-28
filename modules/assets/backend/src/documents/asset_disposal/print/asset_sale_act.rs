//! «Акт приймання-передачі основних засобів» to the buyer is the print form of «Вибуття необоротних
//! активів» (`assets.disposal`) of the kind «Продаж»: the default form of such a document
//! ([`super::oz3::Oz3`] does not apply to a sale).
//!
//! Mandatory details (Art. 9 of Law 996-XIV): the title with the number and the date, the seller
//! (the organization) and the buyer with codes, tax status, addresses and bank accounts, the
//! contract, the objects with inventory and serial numbers, units, quantities, prices and amounts
//! without VAT, VAT and the total, the total in words with the VAT line, the statement of the
//! parties, positions and names of the responsible persons with places to sign.

use module_sdk_ledger::cash::receiving;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::kernel::Currency;
use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Align, Col, Signature, Table},
};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::settlements::main_contract;
use module_sdk_ledger::typed::{FieldSet, TypedRow};
use module_sdk_ledger::vat::VatRate;
use serde::Serialize;

use super::oz3::rows;
use crate::documents::DISPOSAL;
use crate::documents::asset_disposal::{DisposalHeader, DisposalOp};
use crate::print::common::{
    ASSETS_TYP, ASSETS_TYP_PATH, Obj, expect_document, is_sale, number_or_blank, printed,
    serial_column, serial_text,
};

/// The data of the act (`asset_sale_act.typ`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SaleActData {
    frame: Value,
    title: &'static str,
    number: String,
    date: String,
    seller: module_sdk_ledger::Party,
    buyer: Option<module_sdk_ledger::Party>,
    contract: String,
    reason: String,
    intro: String,
    lines: Table,
    count: usize,
    totals: Vec<[String; 2]>,
    words: String,
    vat_words: String,
    statement: &'static str,
    signatures: [Value; 4],
    footnote: &'static str,
    comment: String,
}

/// Code of the form.
pub const ASSET_SALE_ACT: &str = "assets.sale_act";

const TEMPLATE: &str = include_str!("../../../../templates/asset_sale_act.typ");
const TITLE: &str = "Акт приймання-передачі основних засобів";
const LABEL: &str = "Акт приймання-передачі ОЗ покупцю";

/// «Акт приймання-передачі основних засобів» to the buyer.
pub struct AssetSaleAct;

impl PrintForm for AssetSaleAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(ASSET_SALE_ACT, LABEL).document(DISPOSAL)
    }

    /// Only a disposal by sale is handed over to a buyer.
    fn applies(&self, _ctx: &PrintCtx<'_>, doc: &Document) -> Result<bool> {
        is_sale(doc)
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        build(ctx, expect_document(input, LABEL)?)
    }
}

/// The contract as printed: «Договір № … від …» by its number and date
/// (`contract_caption` of the platform).
fn contract_text(ctx: &PrintCtx<'_>, doc: &Document) -> Result<String> {
    let Some(contract) = doc.header.read(DisposalOp::F.contract)? else {
        return Ok(String::new());
    };
    let item = ctx.catalog_item(&contract.id())?;
    // «Основний договір» without a number and a date is no document to refer to
    if !main_contract::printed(&item)? {
        return Ok(String::new());
    }
    module_sdk_ledger::core_catalogs::contract_caption_of(&item)
}

/// The objects of the act and their amounts in the currency of the contract.
struct Sold {
    table: Table,
    net: Amount,
    vat: Amount,
    total: Amount,
    /// The rates of the rows with VAT, in order.
    rates: Vec<String>,
    count: usize,
}

/// The rows of the document; `unit` names the currency.
fn sold_objects(ctx: &PrintCtx<'_>, doc: &Document, unit: &str) -> Result<Sold> {
    // Uses fixed widths (175 mm in total); the name takes the rest.
    let mut table = Table::new(vec![
        Col::fixed("№ з/п", 10, Align::Center),
        Col::text("Найменування об'єкта", 1),
        Col::fixed("Інвентарний номер", 20, Align::Center),
        serial_column(),
        Col::fixed("Од. вим.", 12, Align::Center),
        Col::fixed("Кількість", 16, Align::Right),
        Col::fixed(&format!("Ціна без ПДВ, {unit}"), 24, Align::Right),
        Col::fixed(&format!("Сума без ПДВ, {unit}"), 24, Align::Right),
    ])
    .size(75);
    let (mut net, mut vat, mut total) = (Amount::ZERO, Amount::ZERO, Amount::ZERO);
    let mut rates: Vec<String> = Vec::new();
    let mut count = 0;
    for (i, row) in rows(doc)?.into_iter().enumerate() {
        let Some(asset) = row.asset else {
            continue;
        };
        let obj = Obj::load(ctx, &asset.id())?;
        let amount = printed(row.amount);
        let row_vat = printed(row.vat);
        net += amount;
        vat += row_vat;
        total += amount + row_vat;
        let rate = row
            .vat_rate
            .map_or_else(String::new, |r| r.code().to_string());
        if !row_vat.is_zero() && !rates.contains(&rate) {
            rates.push(rate);
        }
        count += 1;
        table.row(vec![
            (i + 1).to_string(),
            obj.name,
            obj.inventory,
            serial_text(&obj.serial),
            "шт.".to_string(),
            "1".to_string(),
            format::amount(amount),
            format::amount(amount),
        ]);
    }
    table.fit_width(data::PORTRAIT_WIDTH_MM);
    rates.sort();
    Ok(Sold {
        table,
        net,
        vat,
        total,
        rates,
        count,
    })
}

/// The data of the act for a sale.
fn build(ctx: &PrintCtx<'_>, doc: &Document) -> Result<PrintSource> {
    // The payment details come from the bank account of the document.
    let op = DisposalOp::F;
    let currency = receiving::payment_currency(ctx, doc, op.contract.name())?;
    let seller = ctx.payee(doc, op.contract.name(), &currency)?;
    // The prices are in the contract currency: a sale under a contract in euros is printed in
    // euros, its amount in words too.
    let money = Currency::parse(&module_sdk_ledger::fx::document_currency(ctx, doc)?)
        .map_err(|e| Error::validation(e.to_string()))?;
    let unit = if money.is_uah() {
        "грн".to_string()
    } else {
        money.as_str().to_string()
    };
    let buyer = match doc.header.read(DisposalHeader::F.counterparty)? {
        Some(cp) => Some(ctx.party(&cp.id(), doc.date)?),
        None => None,
    };
    let sold = sold_objects(ctx, doc, &unit)?;
    let vat_label = match sold.rates.as_slice() {
        [one] if VatRate::parse(one).is_some_and(VatRate::has_percent) => {
            format!("ПДВ {one}%")
        }
        _ => "ПДВ".to_string(),
    };
    let with_vat = !sold.vat.is_zero();
    let totals = if with_vat {
        vec![
            ["Разом без ПДВ".into(), format::amount(sold.net)],
            [vat_label, format::amount(sold.vat)],
            ["Усього з ПДВ".into(), format::amount(sold.total)],
        ]
    } else {
        vec![["Усього".into(), format::amount(sold.total)]]
    };
    // The phrase without VAT names its cause: the seller (the organization) is not a VAT payer, or
    // the operation is exempt under the contract (`module_sdk_ledger::vat::vat_clause`).
    let vat_words = if with_vat {
        words::vat_words(CurAmount::new(sold.vat, money))
    } else {
        let t =
            module_sdk_ledger::vat::vat_treatment(ctx, doc, Side::Customer, op.contract.name())?;
        module_sdk_ledger::vat::no_vat_text(&t).unwrap_or_else(|| "без ПДВ".into())
    };
    let buyer_name = buyer
        .as_ref()
        .map(|b| b.name.clone())
        .unwrap_or_else(|| "Покупець".to_string());
    // A ФОП with no accountant in the card has no chief accountant, so blank lines are printed
    // instead.
    let seller_accountant = Signature::accountant("", &seller)
        .unwrap_or_else(|| Signature::new("", "", &SignatoryName::BLANK));
    let data = SaleActData {
        frame: data::document_frame(ctx, doc, TITLE),
        title: TITLE,
        number: number_or_blank(doc),
        date: format::date_long(doc.date),
        intro: format!(
            "{} (далі — Продавець) передав, а {} (далі — Покупець) прийняв такі об'єкти основних засобів:",
            seller.name, buyer_name
        ),
        signatures: [
            Signature::head("Від Продавця*", &seller).to_json(),
            Signature::new("Від Покупця", "", &SignatoryName::BLANK).to_json(),
            seller_accountant.to_json(),
            Signature::new("", "", &SignatoryName::BLANK)
                .with_note("за довіреністю № ____________ від ____________________")
                .to_json(),
        ],
        seller,
        buyer,
        contract: contract_text(ctx, doc)?,
        reason: DisposalHeader::read_draft(&doc.header)
            .strict()?
            .reason
            // saturate: a blank text field of a draft prints blank, to be filled in by hand
            .unwrap_or_default(),
        lines: sold.table,
        count: sold.count,
        totals,
        words: words::words(CurAmount::new(sold.total, money)),
        vat_words,
        statement: "Об'єкти передано разом з технічною документацією. Покупець оглянув об'єкти.",
        footnote: "* Відповідальний за здійснення господарської операції і правильність її оформлення",
        comment: doc.comment.clone(),
    };
    Ok(
        data::source(TEMPLATE, &data, data::document_file_name(TITLE, doc))?
            .with_file(ASSETS_TYP_PATH, ASSETS_TYP),
    )
}
