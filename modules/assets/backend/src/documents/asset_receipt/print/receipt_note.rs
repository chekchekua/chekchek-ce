//! «Прибуткова накладна на необоротні активи», the print form of «Надходження необоротних активів»
//! (`assets.receipt`), like «Прибуткова накладна» of the goods. No blank is approved for the receipt
//! (ОЗ-1 is the act of the putting into use, `assets.oz1`), so it is a sheet with the details of
//! ст. 9 Закону № 996-XIV: the supplier, the contract and the supplier's document, every asset with
//! its inventory number (МР № 561 п. 5) and its amounts in the currency of the contract, the taxes
//! withheld from a seller who is a natural person (п. 173.3 ПКУ), and the signatures of the one who
//! hands over, the one who accepts, the head and the chief accountant.

use module_sdk_ledger::kernel::{CurAmount, Currency, SignatoryName};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Align, Col, Signature, Table};
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::sheet::Sheet;
use module_sdk_ledger::typed::{FieldSet, TypedRow};

use crate::documents::RECEIPT;
use crate::documents::asset_receipt::{
    ReceiptHeader, ReceiptHeaderDraft, ReceiptTables, ReceiptTotals,
};
use crate::print::common::{Obj, expect_document, printed};

/// Code of the form.
pub const RECEIPT_NOTE: &str = "assets.receipt_note";
const TITLE: &str = "Прибуткова накладна на необоротні активи";

/// «Прибуткова накладна на необоротні активи».
pub struct ReceiptNote;

/// The assets with their amounts, and the totals `[without VAT, VAT, with VAT]`.
fn objects(ctx: &PrintCtx<'_>, doc: &Document) -> Result<(Table, [Amount; 3])> {
    let mut table = Table::new(vec![
        Col::fixed("№ з/п", 10, Align::Center),
        Col::text("Найменування об'єкта", 2),
        Col::fixed("Інвентарний номер", 22, Align::Center),
        Col::fixed("Кількість, шт.", 17, Align::Right),
        Col::number("Сума без ПДВ"),
        Col::text("Ставка ПДВ", 1),
        Col::number("ПДВ"),
        Col::number("Сума з ПДВ"),
    ])
    .size(75);
    let mut totals = [Amount::ZERO; 3];
    let rows = doc.table_draft(ReceiptTables::F.assets).strict()?;
    for (i, row) in rows.into_iter().enumerate() {
        let Some(asset) = row.asset else {
            continue;
        };
        let obj = Obj::load(ctx, &asset.id())?;
        let amounts = [printed(row.amount), printed(row.vat), printed(row.total)];
        for (total, amount) in totals.iter_mut().zip(amounts) {
            *total += amount;
        }
        let [net, vat, gross] = amounts;
        table.row(vec![
            (i + 1).to_string(),
            obj.name,
            obj.inventory,
            "1".into(),
            format::amount(net),
            format::blank_or(row.vat_rate, |rate| rate.label().to_string()),
            format::amount(vat),
            format::amount(gross),
        ]);
    }
    Ok((table, totals))
}

/// «№ 15 від 03.03.2026» of the supplier's document, blank without a number.
fn supplier_document(number: Option<String>, date: Option<Date>) -> String {
    match (number, date) {
        (Some(n), Some(d)) => format!("№ {n} від {}", format::date(d)),
        (Some(n), None) => format!("№ {n}"),
        (None, Some(d)) => format!("від {}", format::date(d)),
        (None, None) => String::new(),
    }
}

/// The income of a seller who is a natural person and the taxes withheld from it (п. 173.3 ПКУ);
/// nothing for another supplier.
fn seller_taxes(sheet: &mut Sheet, header: &ReceiptHeaderDraft) {
    let sale = &header.person_sale;
    let lines = [
        ("Дохід продавця — фізичної особи, грн", sale.seller_income),
        ("Утримано ПДФО, грн", sale.seller_pdfo),
        ("Утримано військовий збір, грн", sale.seller_military_levy),
        ("До виплати продавцю, грн", sale.seller_net),
    ];
    for (label, amount) in lines {
        if let Some(amount) = amount {
            sheet.total(label, format::amount(amount));
        }
    }
}

impl PrintForm for ReceiptNote {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(RECEIPT_NOTE, TITLE)
            .document(RECEIPT)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, TITLE)?;
        let h = ReceiptHeader::read_draft(&doc.header).strict()?;
        let mut sheet = Sheet::of(ctx, doc, TITLE)?;
        if let Some(supplier) = h.counterparty {
            let party = ctx.party(&supplier.id(), doc.date)?;
            let code = if party.code.is_empty() {
                String::new()
            } else {
                format!(", {} {}", party.code_caption(), party.code)
            };
            sheet.info("Постачальник", format!("{}{code}", party.full_name));
        }
        if let Some(contract) = h.contract {
            sheet.info("Договір", ctx.repr(&contract.to_string())?);
        }
        sheet.info(
            "Документ постачальника",
            supplier_document(h.incoming_number.clone(), h.incoming_date),
        );
        // A document in hryvnias holds no currency code.
        let currency = match h.currency.currency_code {
            Some(currency) => currency,
            None => Currency::UAH,
        };
        sheet.info("Валюта", currency.to_string());
        if let Some(rate) = h.currency.currency_rate {
            sheet.info("Курс НБУ на дату документа", format::rate(rate));
        }

        let (table, [net, vat, gross]) = objects(ctx, doc)?;
        sheet
            .lines(table)
            .total("Разом без ПДВ", format::amount(net))
            .total("ПДВ", format::amount(vat))
            .total("Усього з ПДВ", format::amount(gross))
            .in_words("Усього надійшло на суму", CurAmount::new(gross, currency));
        // The debt the posting books: an advance paid earlier keeps its own rate.
        if let Some(uah) = doc.totals.read(ReceiptTotals::F.total_uah)? {
            sheet.total("Усього, грн", format::amount(uah));
        }
        seller_taxes(&mut sheet, &h);

        let head = Signature::head("Відповідальний за господарську операцію", &sheet.org);
        sheet
            .note("Введення в експлуатацію оформлюється окремим актом.")
            .sign(Signature::new(
                "Здав (від постачальника)",
                "",
                &SignatoryName::BLANK,
            ))
            .sign(Signature::new(
                "Прийняв (матеріально відповідальна особа)",
                "",
                &SignatoryName::BLANK,
            ))
            .sign(head)
            .accountant("Бухгалтерія");
        sheet.source(doc)
    }
}
