//! The cash order of a Z-report, `retail.cash_receipt_order` of `retail.sales_report`: «Прибутковий
//! касовий ордер» (КО-1) for the cash of the ПРРО handed to the desk, or «Видатковий касовий ордер»
//! (КО-2) for the cash issued to its cashier for refunds (додатки 2 і 3 до Положення НБУ № 148).

use chrono::Datelike;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::correspondence::{Correspondence, Leg};
use module_sdk_ledger::print::data;
use module_sdk_ledger::print::{format, words};

use crate::documents::codes::RETAIL_SALES_REPORT;
use crate::documents::retail_sales_report::meta::desk_of;
use crate::documents::retail_sales_report::{
    Handover, LineKind, Payments, ZReportHeader, compute, handover_of,
};
use crate::model::catalogs::Store;
use crate::print::common::{document, shown, source, store_mvo};
use module_sdk_ledger::kernel::{PrescribedBlank, SignatoryName};
use module_sdk_ledger::kinds::CashDesk;
use module_sdk_ledger::typed::{FieldSet, Ref, TypedRow};
use serde::Serialize;

/// Code of the Z-report's cash order. The code says «receipt», but the form also prints the order
/// for a cash refund.
pub const Z_CASH_ORDER: &str = "retail.cash_receipt_order";

const KO1_TEMPLATE: &str = include_str!("../../../../templates/retail_ko1.typ");

/// The cash order of a Z-report for the cash that passed between the ПРРО and the cash desk
/// ([`Handover`]):
/// * handed in: «Прибутковий касовий ордер» (типова форма № КО-1, додаток 2, п. 25 розд. III
///   Положення НБУ № 148), «Роздрібна виручка за Z-звітом № … ПРРО …»;
/// * issued to the cashier of the ПРРО for refunds: «Видатковий касовий ордер» (типова форма № КО-2,
///   додаток 3, п. 26, 27 розд. III). The buyers sign no order: their refund is a fiscal check
///   (п. 24 розд. III).
///
/// The correspondence is that of the entries: 308. A report posted before the cash of the ПРРО went
/// to 308 prints the accounts of its own entries, with the VAT in them.
///
/// The number is the cash order number reserved from the cash desk's continuous numbering
/// (`cashOrderNumber`, `retail.salesReport.reserveCashOrderNumber` → mod-cash
/// `cash.orderNumber.reserve` of the kind «receipt» or «expense»); without it the number is left
/// blank to be written in by hand. One form serves both cases, so a Z-report's print menu always
/// offers the right order.
pub struct ZCashOrder;

/// The data of the templates `retail_ko1.typ` (КО-1) and `retail_ko2.typ` (КО-2): a key that is
/// `None` belongs to the other form and is not written.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
struct CashOrder {
    frame: Value,
    form_ref: [&'static str; 4],
    form_code: &'static str,
    org_name: String,
    org_code: String,
    title: &'static str,
    number: String,
    date: String,
    /// The correspondence rows: the cells of the form's table (6 for КО-1, 7 for КО-2).
    lines: Vec<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    received_from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    issued_to: Option<String>,
    basis: String,
    words: String,
    vat_words: String,
    figures: String,
    attachment: String,
    /// The names under the signatures: «(підпис, прізвище, ініціали)» of forms КО-1, КО-2
    /// ([`PrescribedBlank::NbuCash`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    director: Option<SignatoryName>,
    accountant: SignatoryName,
    cashier: SignatoryName,
}

/// A name on forms КО-1, КО-2 ([`PrescribedBlank::NbuCash`]).
fn ko(name: &str) -> SignatoryName {
    SignatoryName::on_blank(name, PrescribedBlank::NbuCash)
}

/// The cashier of the store's cash desk (an employee record) as written on the form; blank if there
/// is no cash desk or cashier.
fn desk_cashier(
    ctx: &PrintCtx<'_>,
    desk: Option<&module_sdk_ledger::catalog::CatalogItem>,
    on: chrono::NaiveDate,
) -> Result<SignatoryName> {
    Ok(match desk {
        Some(d) => match module_sdk_ledger::cash::desk_cashier(ctx, d, on)? {
            Some(s) => ko(&s.full()),
            None => SignatoryName::BLANK,
        },
        None => SignatoryName::BLANK,
    })
}

/// The number of a cash order as printed: if blank, a line to write it in by hand.
fn order_number(number: String) -> String {
    if number.trim().is_empty() {
        "______".to_string()
    } else {
        number
    }
}

fn date_quoted(d: Date) -> String {
    format!(
        "«{:02}» {} {} року",
        d.day(),
        format::month_genitive(d.month()),
        d.year()
    )
}

impl PrintForm for ZCashOrder {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(
            Z_CASH_ORDER,
            "Касовий ордер на виручку або повернення (КО-1 / КО-2)",
        )
        .document(RETAIL_SALES_REPORT)
        .landscape()
    }

    fn applies(&self, ctx: &PrintCtx<'_>, doc: &Document) -> Result<bool> {
        Ok(handover_of(ctx, doc)?.is_some())
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, "Касовий ордер")?;
        match handover_of(ctx, doc)? {
            Some(Handover::HandedIn(amount)) => receipt_order(ctx, doc, amount),
            Some(Handover::Issued(amount)) => payment_order(ctx, doc, amount),
            None => Err(Error::business(
                "Готівки Z-звіту до каси не здано й з каси не видано: касовий ордер не складається",
            )),
        }
    }
}

/// The desk of the Z-report.
fn report_desk(doc: &Document, store: &Store) -> Result<Option<Ref<CashDesk>>> {
    Ok(desk_of(doc.header.read(ZReportHeader::F.cash_desk)?, store))
}

/// «Прибутковий касовий ордер» (КО-1) with its receipt on the cash handed in.
fn receipt_order(ctx: &PrintCtx<'_>, doc: &Document, net: Amount) -> Result<PrintSource> {
    let title = "Прибутковий касовий ордер";
    let store = crate::print::common::store_of(ctx, doc)?;
    let org = ctx.organization(&doc.org, doc.date)?;
    let desk = match report_desk(doc, &store)? {
        Some(d) => Some(ctx.catalog_item(&d.id())?),
        None => None,
    };
    let cashier = desk_cashier(ctx, desk.as_ref(), doc.date)?;
    let legs = cash_legs(ctx, doc)?;
    let lines: Vec<Vec<String>> = legs
        .iter()
        .enumerate()
        .map(|(i, leg)| {
            vec![
                (i + 1).to_string(),
                leg.account.code().to_string(),
                String::new(),
                format::amount(leg.amount),
                String::new(),
                String::new(),
            ]
        })
        .collect();
    let vat = cash_vat(ctx, doc, &store, &legs)?;
    let (units, cents) = units_cents(net);
    let h = ZReportHeader::read_draft(&doc.header).strict()?;
    let number = shown(h.cash_order_number.clone());
    let mut frame = order_frame(ctx, doc, title, &number);
    frame["landscape"] = Value::Bool(true);
    let mvo = store_mvo(ctx, &store, doc.date)?;
    let received_from = match &mvo {
        Some(m) => ko(&m.full()).to_string(),
        None => cashier.to_string(),
    };
    let order = CashOrder {
        frame,
        form_ref: [
            "Додаток 2",
            "до Положення про ведення касових операцій",
            "у національній валюті в Україні",
            "(пункт 25 розділу III)",
        ],
        form_code: "Типова форма № КО-1",
        org_name: org.full_name.clone(),
        org_code: org.code.clone(),
        title,
        number: order_number(number),
        date: date_quoted(doc.date),
        lines,
        received_from: Some(received_from),
        issued_to: None,
        basis: format!(
            "Роздрібна виручка за Z-звітом № {} ПРРО {} ({})",
            shown(h.z_fiscal_number.clone()),
            shown(h.prro_fiscal_number.clone()),
            store.name
        ),
        words: words::words_uah(net),
        vat_words: if vat.is_positive() {
            words::vat_words_uah(vat)
        } else {
            String::new()
        },
        figures: format!("{units} грн {cents} коп."),
        attachment: format!(
            "фіскальний звітний чек (Z-звіт) № {}",
            shown(h.z_fiscal_number.clone())
        ),
        director: None,
        accountant: ko(&org.accountant),
        cashier,
    };
    source(
        KO1_TEMPLATE,
        &order,
        data::document_file_name("Прибутковий касовий ордер (Z-звіт)", doc),
    )
}

/// The «Кореспондуючий рахунок, субрахунок» rows of a Z-report's cash order: the accounts that the
/// document's entries set against the cash desk, with the amount each brings into it (from the
/// entries; Положення НБУ № 148, додатки 2 і 3; Закон № 996-XIV ст. 9 ч. 2). Their sum is the
/// order's net cash.
fn cash_legs(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Vec<Leg>> {
    Ok(Correspondence::document(ctx, doc)?.against(module_sdk_ledger::acc::CASH_UAH.code()))
}

/// VAT of the cash order: a handover of cash (308) is no sale and has none. A report posted before
/// 308 has the VAT of its net cash (with the sign of `salesCash − returnsCash`): the sales VAT in
/// proportion to the cash part of sales, minus the VAT of cash returns; zero for an organization
/// that is not a VAT payer. Printed under the amount in words on the cash orders (п. 25, 26
/// розд. III Положення НБУ № 148: «у тому числі ПДВ»).
fn cash_vat(ctx: &PrintCtx<'_>, doc: &Document, store: &Store, legs: &[Leg]) -> Result<Amount> {
    let handover = legs.iter().all(|leg| {
        leg.account
            .code()
            .starts_with(module_sdk_ledger::acc::CASH.code())
    });
    if handover || !ctx.is_vat_payer(&doc.org, doc.date)? {
        return Ok(Amount::ZERO);
    }
    let lines = compute(ctx, doc, Some(store), true)?;
    let gross_cash = Payments::of(doc)?.sales_cash;
    let sales: Amount = lines
        .iter()
        .filter(|l| l.kind == LineKind::Sale)
        .map(|l| l.amount.amount())
        .sum();
    let vat: Amount = lines
        .iter()
        .filter(|l| l.kind == LineKind::Sale)
        .map(|l| l.vat)
        .sum();
    let cash_vat = if sales.is_zero() {
        Amount::ZERO
    } else {
        vat.mul_dec(gross_cash.decimal() / sales.decimal())
    };
    let ret_vat: Amount = lines
        .iter()
        .filter(|l| {
            l.kind != LineKind::Sale && l.pay == crate::documents::retail_sales_report::Pay::Cash
        })
        .map(|l| l.vat)
        .sum();
    Ok(cash_vat - ret_vat)
}

/// The page frame of a Z-report's cash order: the caption gives the order's own number (from the
/// cash desk numbering) and the report it is drawn up for.
fn order_frame(ctx: &PrintCtx<'_>, doc: &Document, title: &str, number: &str) -> Value {
    let mut frame = data::document_frame(ctx, doc, title);
    let order = if number.trim().is_empty() {
        title.to_string()
    } else {
        format!("{title} № {} від {}", number.trim(), format::date(doc.date))
    };
    let caption = format!("{order} до Z-звіту {}", doc.number);
    frame["title"] = Value::String(caption.clone());
    frame["footer"] = Value::String(caption);
    frame
}

/// «Грн коп.» of an amount: `("1 234", "50")`.
fn units_cents(a: Amount) -> (String, String) {
    match format::amount(a).split_once(',') {
        Some((u, c)) => (u.to_string(), c.to_string()),
        None => (format::amount(a), "00".into()),
    }
}

const KO2_TEMPLATE: &str = include_str!("../../../../templates/retail_ko2.typ");

/// «Видатковий касовий ордер» (типова форма № КО-2, додаток 3 до Положення НБУ № 148, п. 26
/// розд. III) for the cash the desk issued to the cashier of the ПРРО, because the shift's cash
/// sales did not cover the refunds. It is numbered in the cash desk's continuous numbering
/// (`cashOrderNumber`, reserved by `retail.salesReport.reserveCashOrderNumber` with the kind
/// «expense») and signed by the cashier who received the cash (п. 27 розд. III).
fn payment_order(ctx: &PrintCtx<'_>, doc: &Document, refund: Amount) -> Result<PrintSource> {
    let title = "Видатковий касовий ордер";
    let store = crate::print::common::store_of(ctx, doc)?;
    let org = ctx.organization(&doc.org, doc.date)?;
    let desk = match report_desk(doc, &store)? {
        Some(d) => Some(ctx.catalog_item(&d.id())?),
        None => None,
    };
    let cashier = desk_cashier(ctx, desk.as_ref(), doc.date)?;
    let legs = cash_legs(ctx, doc)?;
    let h = ZReportHeader::read_draft(&doc.header).strict()?;
    let number = shown(h.cash_order_number.clone());
    let rows: Vec<Vec<String>> = legs
        .iter()
        .enumerate()
        .map(|(i, leg)| {
            vec![
                (i + 1).to_string(),
                number.clone(),
                format::date(doc.date),
                leg.account.code().to_string(),
                String::new(),
                format::amount(-leg.amount),
                String::new(),
            ]
        })
        .collect();
    let vat = -cash_vat(ctx, doc, &store, &legs)?;
    let issued_to = match store_mvo(ctx, &store, doc.date)? {
        Some(seller) => ko(&seller.full()).to_string(),
        None => cashier.to_string(),
    };
    let (units, cents) = units_cents(refund);
    let z = shown(h.z_fiscal_number.clone());
    let order = CashOrder {
        frame: order_frame(ctx, doc, title, &number),
        form_ref: [
            "Додаток 3",
            "до Положення про ведення касових операцій",
            "у національній валюті в Україні",
            "(пункт 26 розділу III)",
        ],
        form_code: "Типова форма № КО-2",
        org_name: org.full_name.clone(),
        org_code: org.code.clone(),
        title,
        number: order_number(number),
        date: date_quoted(doc.date),
        lines: rows,
        received_from: None,
        issued_to: Some(issued_to),
        basis: format!(
            "Готівка касирові ПРРО на повернення коштів покупцям за Z-звітом № {z} ПРРО {} ({})",
            shown(h.prro_fiscal_number.clone()),
            store.name
        ),
        words: words::words_uah(refund),
        vat_words: if vat.is_positive() {
            words::vat_words_uah(vat)
        } else {
            String::new()
        },
        figures: format!("{units} грн {cents} коп."),
        attachment: format!("фіскальний звітний чек (Z-звіт) № {z}"),
        director: Some(ko(&org.director)),
        accountant: ko(&org.accountant),
        cashier,
    };
    source(
        KO2_TEMPLATE,
        &order,
        data::document_file_name("Видатковий касовий ордер (Z-звіт)", doc),
    )
}
