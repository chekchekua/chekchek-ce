//! «Розрахунок теперішньої вартості орендних платежів» (`finance.lease_present_value`) is the
//! default print form of «Отримання в оренду» (`finance.lease_recognition`; НП(С)БО 14 розд. II
//! п. 1), with the mandatory details of ст. 9 Закону № 996-XIV: the title, number and date, the
//! organization, the contract, the payments with their discount factors and present values, the
//! recognized amount (the lesser of the fair value and the present value), also in words, and the
//! signatures. For an operating lease it prints the value of the object on the off-balance account
//! 01.

use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::correspondence::Correspondence;
use module_sdk_ledger::print::{
    data,
    data::{Col, Table},
};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::FieldSet;
use serde::Serialize;

use crate::documents::lease_recognition::{RECOGNITION, RecognitionHeader, Recognized};
use crate::model::contract;
use crate::print::common::{contract_info, num, signatures};
use crate::queries::lease_measure::{LeaseMeasure, lease_measure};

/// The data of the template `lease_present_value.typ`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LeaseData<'a> {
    frame: Value,
    title: &'a str,
    number: &'a str,
    date: String,
    org: &'a Party,
    info: Vec<(String, String)>,
    rows: Value,
    totals: Vec<(String, String)>,
    words: String,
    words_label: &'a str,
    note: String,
    signatures: Value,
}

/// Code of the form.
pub const LEASE_PV_PRINT: &str = "finance.lease_present_value";

const LEASE_TEMPLATE: &str = include_str!("../../../../templates/lease_present_value.typ");

pub struct LeasePresentValue;

/// The lessee's initial direct costs on 152 of the contract's object: the debits of 152 by the
/// object from the start of the recognition year up to `to` (or the recognition date, if later),
/// except the recognition itself (against the liability account).
pub fn initial_direct_costs(
    read: &dyn PostingReads,
    doc: &Document,
    c: &contract::FinContract,
    to: Date,
) -> Result<Amount> {
    let Some(asset) = c.terms.asset else {
        return Ok(Amount::ZERO);
    };
    let assets_in = module_sdk_ledger::acc::FIXED_ASSET_ACQUISITION.code();
    if read.account(assets_in)?.is_none() {
        return Ok(Amount::ZERO);
    }
    let from = kernel::dates::first_day_of_year(doc.date);
    let to = to.max(doc.date);
    let mut q = CorrQuery::new(assets_in, from, to);
    q.sub_filter[0] = Some(asset.id().to_string());
    Ok(read
        .corr_turnovers_by_subconto(&doc.org, &q)?
        .iter()
        .filter(|r| !r.corr.starts_with(c.terms.account.as_str()))
        .map(|r| r.dr)
        .sum())
}

impl PrintForm for LeasePresentValue {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(
            LEASE_PV_PRINT,
            "Розрахунок теперішньої вартості орендних платежів",
        )
        .document(RECOGNITION)
        .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "розрахунок друкується з документа «Отримання в оренду»",
            ));
        };
        let title = "Розрахунок теперішньої вартості орендних платежів";
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = RecognitionHeader::read_draft(&doc.header).strict()?;
        let c = match h.contract {
            Some(r) => contract::load(&ctx.read(), &r.id())?,
            None => None,
        };
        let recognized = match h.amount {
            Some(amount) => amount,
            // A draft without the amount prints zero, as the form shows it.
            None => Amount::ZERO,
        };
        let body = match &c {
            None => Body::without_contract(recognized),
            Some(c) => match Recognized::of(c, recognized) {
                Recognized::Finance(amount) => finance_lease(ctx, doc, c, amount)?,
                Recognized::Operating(value) => Body::of_the_object(ctx, c, value),
            },
        };
        let data = LeaseData {
            frame: data::document_frame(ctx, doc, title),
            title,
            number: &doc.number,
            date: format::date_long(doc.date),
            org: &org,
            info: body.info,
            rows: body.rows,
            totals: body.totals,
            words: body.words,
            words_label: body.words_label,
            note: body.note,
            signatures: signatures(&org),
        };
        Ok(PrintSource::new(
            LEASE_TEMPLATE,
            serde_json::to_value(&data)?,
            data::document_file_name(title, doc),
        ))
    }
}

/// What the form shows of the contract and its lease.
struct Body {
    info: Vec<(String, String)>,
    rows: Value,
    totals: Vec<(String, String)>,
    words: String,
    words_label: &'static str,
    note: String,
}

impl Body {
    /// A draft without a contract: only its amount in words.
    fn without_contract(recognized: Amount) -> Body {
        Body {
            info: Vec::new(),
            rows: Value::Null,
            totals: Vec::new(),
            words: words::words_uah(recognized),
            words_label: "Вартість об'єкта на рахунку 01",
            note: String::new(),
        }
    }

    /// An operating lease. The amount of the document is in hryvnias: the card's «Вартість об'єкта
    /// за договором (рахунок 01)», posted to 01 as it is (НП(С)БО 14 розд. II п. 4).
    fn of_the_object(ctx: &PrintCtx<'_>, c: &contract::FinContract, value: Amount) -> Body {
        Body {
            info: contract_info(ctx, c),
            totals: vec![(
                "Вартість об'єкта за договором (рахунок 01)".into(),
                format::amount(value),
            )],
            note: "Об'єкт операційної оренди обліковується на позабалансовому рахунку 01 «Орендовані необоротні активи» за вартістю, вказаною в договорі.".into(),
            ..Body::without_contract(value)
        }
    }
}

/// A finance lease: the payments with their present value, the recognized amount and the discount
/// rate. The amount of the document is in the currency of the contract (it is converted into Дт
/// 152 Кт 531).
fn finance_lease(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    c: &contract::FinContract,
    recognized: CurAmount,
) -> Result<Body> {
    let m = lease_measure(&c.terms)?;
    let mut info = contract_info(ctx, c);
    info.push((
        "Ставка дисконтування".into(),
        format!(
            "{} % річних ({} % на місяць)",
            format::decimal(m.rate.value(), 0, 4),
            format::decimal(m.monthly_rate.value(), 0, 6)
        ),
    ));

    let read = ctx.read();
    // now: other documents enter these costs after the recognition; the form shows the ones
    // entered by the day it is printed.
    let direct = initial_direct_costs(&read, doc, c, read.today())?;

    // The recognition entry of the document (Дт 152 Кт 531), from its entries.
    let recognition = Correspondence::document_selected(ctx, doc, |e| {
        e.cr == module_sdk_ledger::acc::FINANCE_LEASE_LIABILITIES.code()
    })?;
    let mut note = "НП(С)БО 14 «Оренда», розд. II п. 1: об'єкт фінансової оренди й зобов'язання визнаються за найменшою з оцінок — справедливою вартістю активу або теперішньою вартістю суми мінімальних орендних платежів; ставка дисконтування — ставка орендодавця, якщо її неможливо визначити, — ставка можливого запозичення орендаря.".to_string();
    if !recognition.is_empty() {
        note = format!("{note} Проводка: {}.", recognition.codes());
    }
    Ok(Body {
        info,
        rows: payment_rows(&m),
        totals: finance_totals(&m, recognized.amount(), direct),
        words: words::words(recognized),
        words_label: "Визнано активом і зобов'язанням",
        note,
    })
}

/// The payments with their discount factors and present values.
fn payment_rows(m: &LeaseMeasure) -> Value {
    let mut t = Table::new(vec![
        Col::center("№"),
        Col::center("Дата платежу"),
        num("Платіж"),
        num("Коефіцієнт дисконтування"),
        num("Теперішня вартість"),
    ]);
    for p in &m.payments {
        t.row(vec![
            p.n.to_string(),
            format::date(p.date),
            format::amount(p.payment),
            format::decimal(p.factor.decimal(), 6, 6),
            format::amount(p.present_value),
        ]);
    }
    t.bold_row(vec![
        String::new(),
        "Разом".into(),
        format::amount(m.minimum_payments),
        String::new(),
        format::amount(m.present_value),
    ]);
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    t.to_json()
}

/// The estimates of the lease and the amount recognized. The lessee's initial `direct` costs raise
/// the value of the asset (НП(С)БО 14 розд. II п. 1 абз. 2, ред. наказу № 468, з 07.02.2023):
/// «Надходження необоротних активів» books them on 152 of the object, and they are commissioned
/// together with it.
fn finance_totals(m: &LeaseMeasure, recognized: Amount, direct: Amount) -> Vec<(String, String)> {
    let mut totals = vec![
        ("Мінімальні орендні платежі", m.minimum_payments),
        ("Теперішня вартість", m.present_value),
    ];
    if let Some(fair_value) = m.fair_value {
        totals.push(("Справедлива вартість об'єкта", fair_value));
    }
    totals.push(("Визнано (менша з двох)", recognized));
    if direct.is_positive() {
        totals.extend([
            (
                "Первісні прямі витрати орендаря (рахунок 152 за об'єктом)",
                direct,
            ),
            (
                "Вартість активу (визнано + прямі витрати)",
                recognized + direct,
            ),
        ]);
    }
    totals.push((
        "Фінансові витрати за весь строк",
        m.minimum_payments - recognized,
    ));
    totals
        .into_iter()
        .map(|(label, amount)| (label.to_string(), format::amount(amount)))
        .collect()
}
