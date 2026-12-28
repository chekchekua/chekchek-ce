//! «Акт коригування вартості поставки»: the default print form of «Коригування реалізації»
//! (`trade.sales_adjustment`).
//!
//! This primary document has no official form; the parties draw it up with the mandatory details of
//! Art. 9 of Law 996-XIV and п. 2.3 of Положення № 88: the title, number and date; the supplier
//! (the organization) and the buyer with codes, tax status, addresses and bank accounts; the
//! contract; the original waybill and the agreement the change rests on; the content and volume of
//! the operation (every row with the quantity and price before and after the change, prices without
//! VAT for documents with VAT, and the decrease); the decrease without VAT, its VAT and the total;
//! the total in words; and the representatives of both parties with places to sign. The act is the
//! basis of the entries Dt 704 Ct 361 and Dt 643 Ct 704 and of the «Розрахунок коригування» to the
//! tax invoice of the sale (п. 192.1 ПКУ).
//!
//! Prints in Ukrainian, English (Price Adjustment Act, an additional copy, Положення № 88 п. 1.4) or
//! both; by default in the «Мова документів» of the contract or the counterparty.

use module_sdk_ledger::kernel::Currency;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::super::model::{AdjustmentGoodsRow, SalesAdjustmentHeader};
use module_sdk_ledger::print::{
    data,
    data::{Col, Table},
};
use module_sdk_ledger::print::{format, lang, words};

use crate::documents::codes::SALES_ADJUSTMENT;
use crate::documents::common::{VatMode, doc_vat_mode};
use crate::documents::sales_adjustment::TABLES as ADJUSTMENT_TABLES;
use crate::documents::sales_adjustment::lines::doc_changes;
use crate::print::common::{
    PrintLine, RESPONSIBLE_NOTE, RESPONSIBLE_NOTE_EN, Sums, add_hryvnias, contract_currency,
    contract_text_in, currency_suffix, document_hryvnias, document_language, document_reference_in,
    item_name_unit, item_names_en, no_vat_phrase, no_vat_phrase_en, party_of, totals_in,
    vat_words_in,
};

/// Code of the form.
pub const ADJUSTMENT_ACT: &str = "trade.adjustment_act";

const TEMPLATE: &str = include_str!("../../../../templates/adjustment_act.typ");

/// «Акт коригування вартості поставки».
pub struct AdjustmentAct;

/// Price per unit without VAT of an amount (the price itself when there is no VAT in it).
fn net_price(price: Price, qty: Qty, net: Amount, vat: Amount, mode: VatMode) -> Price {
    if mode == VatMode::Included && !vat.is_zero() {
        // saturate: a line of zero quantity prints its price as entered
        net.unit_price(qty).unwrap_or(price)
    } else {
        price
    }
}

impl PrintForm for AdjustmentAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(ADJUSTMENT_ACT, "Акт коригування вартості поставки")
            .document(SALES_ADJUSTMENT)
            .default_form()
            // Price Adjustment Act for a nonresident; a primary document
            .multilingual()
            .primary_document()
    }

    fn default_language(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintLanguage> {
        match input {
            PrintInput::Document(doc) => document_language(ctx, doc, "contract"),
            // The form prints from a document only (`build` refuses the rest).
            PrintInput::Report { .. } | PrintInput::CatalogItem(_) => Ok(PrintLanguage::Uk),
        }
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "«Акт коригування вартості поставки» друкується з документа",
            ));
        };
        let l = ctx.language();
        let (title, title_en) = ("Акт коригування вартості поставки", "Price Adjustment Act");
        let currency = contract_currency(ctx, doc, "contract")?;
        let org = ctx.payee(doc, "contract", currency.as_str())?;
        let buyer = party_of(ctx, doc, "counterparty")?;
        let mode = doc_vat_mode(ctx, doc)?;
        let with_vat = mode != VatMode::None;
        let no_vat = no_vat_phrase(ctx, doc)?;
        let no_vat_en = no_vat_phrase_en(ctx, doc)?;
        let lines = changed_lines(ctx, doc, mode)?;
        let table = changes_table(l, &lines, with_vat, currency);
        let lines: Vec<PrintLine> = lines.into_iter().map(|l| l.decrease).collect();
        let sums = Sums::of(&lines, currency);
        let mut totals = decrease_totals(l, &lines, sums, with_vat);
        add_hryvnias(ctx, l, doc, sums, document_hryvnias(doc)?, &mut totals)?;

        let sale = doc
            .header
            .read(super::super::model::SalesAdjustmentHeader::F.sale)?
            .map(|r| r.id())
            .or(doc.based_on);
        let sale_in = |l| match sale {
            Some(id) => document_reference_in(l, ctx, &id),
            None => Ok(String::new()),
        };
        let vat = if with_vat {
            (
                words::vat_words(sums.vat_cur()),
                words::vat_words_en(sums.vat_cur()),
            )
        } else {
            (no_vat.clone(), no_vat_en.clone())
        };
        let (statement, statement_en) = statement(
            (&org, buyer.as_ref()),
            (&sale_in(PrintLanguage::Uk)?, &sale_in(PrintLanguage::En)?),
            lang::words_lower(sums.total_cur()),
            vat,
        );

        let data = json!({
            "frame": lang::document_frame(ctx, doc, title, title_en, true),
            "title": title,
            "titles": lang::title_lines(l, title, title_en, &doc.number, doc.date),
            "subtitle": lang::t(l, "(зміна ціни після постачання)", "(a price changed after the supply)"),
            "number": doc.number,
            "date": format::date_long(doc.date),
            "supplier": org,
            "buyer": buyer,
            "parties": [
                [lang::t(l, "Постачальник", "Supplier"), &org],
                [lang::t(l, "Покупець", "Buyer"), &buyer],
            ],
            "info": [
                [lang::t(l, "Договір", "Contract"), contract_text_in(l, ctx, doc, "contract")?],
                [lang::t(l, "Документ поставки", "Supply document"), sale_in(l)?],
                [
                    lang::t(l, "Підстава зміни ціни", "Reason for the price change"),
                    doc.header.text_at(SalesAdjustmentHeader::F.basis)?,
                ],
            ],
            "currency": currency,
            "lines": table.to_json(),
            "count": lines.len(),
            "countLabel": lang::t(l, "Усього найменувань", "Total items"),
            "totals": totals,
            "words": lang::text_value(lang::words(l, sums.total_cur())),
            "wordsLabel": lang::t(l, "Сума зменшення", "Amount of the decrease"),
            "vatWords": lang::text_value(vat_words_in(l, &lines, sums, with_vat, (&no_vat, &no_vat_en))),
            "statement": lang::text_value(lang::paragraphs(l, statement, statement_en)),
            "signatures": [
                lang::head_signature(l, "Від Постачальника*", "For the Supplier*", &org),
                lang::blank_signature(l, "Від Покупця", "For the Buyer"),
            ],
            "footnote": lang::t(l, RESPONSIBLE_NOTE, RESPONSIBLE_NOTE_EN),
            "comment": doc.comment,
            "commentLabel": lang::t(l, "Коментар", "Comment"),
        });
        Ok(PrintSource::new(
            TEMPLATE,
            data,
            lang::document_file_name(l, title, title_en, doc),
        ))
    }
}

/// What the parties agreed: the decrease of the value of the supply `sale`, in words with its VAT.
/// The pairs of texts and the result are (Ukrainian, English).
fn statement(
    (org, buyer): (&Party, Option<&Party>),
    sale: (&str, &str),
    decrease: (String, String),
    vat: (String, String),
) -> (String, String) {
    let (buyer, buyer_en) = match buyer {
        Some(b) => (b.name.as_str(), b.name_en.as_str()),
        None => ("", ""),
    };
    let under = |phrase: &str, sale: &str| {
        if sale.is_empty() {
            String::new()
        } else {
            format!(" {phrase} {sale}")
        }
    };
    (
        format!(
            "Постачальник {} і Покупець {buyer} погодили зменшення вартості поставки{}. Вартість поставки зменшено на {}, {}. На суму зменшення зменшується заборгованість Покупця (або збільшується його переплата).",
            org.name,
            under("за документом", sale.0),
            decrease.0,
            vat.0,
        ),
        format!(
            "The Supplier {} and the Buyer {buyer_en} have agreed to decrease the value of the supply{}. The value of the supply is decreased by {}, {}. The debt of the Buyer is decreased (or its overpayment is increased) by this amount.",
            org.name_en,
            under("under", sale.1),
            decrease.1,
            vat.1,
        ),
    )
}

/// A line of the act: the quantity and the price before the change, and the line of the decrease
/// with those after it.
struct ChangedLine {
    qty_before: Qty,
    price_before: Price,
    decrease: PrintLine,
}

/// The rows of the adjustment: the goods, then the services.
fn changed_lines(ctx: &PrintCtx<'_>, doc: &Document, mode: VatMode) -> Result<Vec<ChangedLine>> {
    let rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
    let changes = doc_changes(&rates, doc, mode)?;
    // The goods and the services rows share the keys of the fields.
    let g = AdjustmentGoodsRow::F;
    // saturate: a blank quantity in a row prints as zero, as the form shows it
    let qty = |row: &Row, field| -> Result<Qty> { Ok(row.read(field)?.unwrap_or(Qty::ZERO)) };
    // saturate: a blank price in a row prints as zero, as the form shows it
    let price = |row: &Row, field| -> Result<Price> { Ok(row.read(field)?.unwrap_or(Price::ZERO)) };

    let mut lines = Vec::new();
    for t in ADJUSTMENT_TABLES {
        for (i, row) in doc.rows(t).iter().enumerate() {
            let (before, after, decrease) = changes
                .get(&(t, i))
                .copied()
                .ok_or_else(|| Error::internal("a row of the adjustment without its change"))?;
            let item = row.read(g.item)?.map(|r| r.id());
            let (name, unit) = item_name_unit(ctx, item)?;
            let (name_en, unit_en) = if ctx.language().has_en() {
                item_names_en(ctx, item)?
            } else {
                (String::new(), String::new())
            };
            let (qty_before, qty_after) = (qty(row, g.qty_before)?, qty(row, g.qty)?);
            let (price_before, price_after) = (price(row, g.price_before)?, price(row, g.price)?);
            lines.push(ChangedLine {
                qty_before,
                price_before: net_price(price_before, qty_before, before.net(), before.vat, mode),
                decrease: PrintLine {
                    name,
                    unit,
                    qty: qty_after,
                    price: net_price(price_after, qty_after, after.net(), after.vat, mode),
                    net: decrease.net(),
                    vat: decrease.vat,
                    total: decrease.total,
                    rate: match row.read(g.change.vat_rate)? {
                        Some(rate) => rate.code().to_string(),
                        None => String::new(),
                    },
                    name_en,
                    unit_en,
                },
            });
        }
    }
    Ok(lines)
}

/// The table of the changes; the prices of a document with VAT are without it.
fn changes_table(
    l: PrintLanguage,
    lines: &[ChangedLine],
    with_vat: bool,
    currency: Currency,
) -> Table {
    let cur = currency_suffix(currency);
    let (kind, kind_en) = if with_vat {
        (" без ПДВ", " excl. VAT")
    } else {
        ("", "")
    };
    let money = |uk: &str, en: &str| {
        Col::number(&lang::t(
            l,
            &format!("{uk}{kind}{cur}"),
            &format!("{en}{kind_en}{cur}"),
        ))
    };
    let mut table = Table::new(vec![
        Col::center("№"),
        Col::text(
            &lang::t(l, "Товар (робота, послуга)", "Goods (works, services)"),
            1,
        ),
        Col::center(&lang::t(l, "Од. вим.", "Unit")),
        Col::number(&lang::t(l, "Кількість до", "Quantity before")),
        money("Ціна до", "Price before"),
        Col::number(&lang::t(l, "Кількість після", "Quantity after")),
        money("Ціна після", "Price after"),
        money("Зменшення", "Decrease"),
    ]);
    for (i, line) in lines.iter().enumerate() {
        let after = &line.decrease;
        table.row(vec![
            (i + 1).to_string(),
            lang::lines(l, &after.name, &after.name_en),
            lang::lines(l, &after.unit, &after.unit_en),
            lang::qty(l, line.qty_before),
            lang::price(l, line.price_before),
            lang::qty(l, after.qty),
            lang::price(l, after.price),
            lang::amount(l, after.net),
        ]);
    }
    table.fit_width(data::PORTRAIT_WIDTH_MM);
    table
}

/// The totals named as the decrease: «Зменшення без ПДВ», «ПДВ», «Усього зменшення з ПДВ».
fn decrease_totals(l: PrintLanguage, lines: &[PrintLine], sums: Sums, with_vat: bool) -> Value {
    let mut totals = totals_in(l, lines, sums, with_vat);
    let labels = if with_vat {
        vec![
            (0, lang::t(l, "Зменшення без ПДВ", "Decrease excl. VAT")),
            (
                2,
                lang::t(l, "Усього зменшення з ПДВ", "Total decrease incl. VAT"),
            ),
        ]
    } else {
        vec![(0, lang::t(l, "Усього зменшення", "Total decrease"))]
    };
    for (row, label) in labels {
        totals[row][0] = json!(label);
    }
    totals
}
