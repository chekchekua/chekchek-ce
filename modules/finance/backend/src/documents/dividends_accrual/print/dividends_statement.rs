//! «Розрахунок нарахування дивідендів» (`finance.dividends_statement`) is the default print form of
//! «Нарахування дивідендів» (`finance.dividends_accrual`): the decision of the participants and the
//! statement by participant.
//!
//! Mandatory details of a primary document (ст. 9 Закону № 996-XIV): the title, number and date,
//! the organization, the content of the operation (the decision of the participants, the period of
//! the profit, the grounds of the rates), its measures (the dividends, the share, the ПДФО and the
//! military levy withheld at the accrual, the amount to pay, the total in words), the accounting
//! entries, and the positions and names of the persons responsible for the operation (the head and
//! the chief accountant).

use module_sdk_ledger::core_catalogs::CounterpartyData;
use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::correspondence::Correspondence;
use module_sdk_ledger::print::{
    data,
    data::{Col, Table},
};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::{FieldSet, Ref};
use serde::Serialize;

use crate::documents::dividends_accrual::{
    DividendsAccrual, DividendsHeader, DividendsHeaderDraft, DividendsTables, DividendsTotals,
    DividendsTotalsDraft,
};
use crate::print::common::or_blank;
use crate::queries::dividends::special_on;

/// Code of the form.
pub const DIVIDENDS_PRINT: &str = "finance.dividends_statement";

const TEMPLATE: &str = include_str!("../../../../templates/dividends_accrual.typ");

/// Title of the form.
const TITLE: &str = "Розрахунок нарахування дивідендів";

/// The note under the statement.
const NOTE: &str = "Дивіденди виплачуються за вирахуванням утриманих податків.";

/// [`NOTE`] of a resident of Дія Сіті on the special conditions, who also pays the tax on the
/// withdrawn capital.
const NOTE_SPECIAL: &str = "Дивіденди виплачуються за вирахуванням утриманих податків. Податок на виведений капітал резидента Дія Сіті на особливих умовах нараховується датою виплати дивідендів (пп. 135.2.1.1, 137.10.4.1 ПКУ).";

pub struct DividendsStatement;

/// The data of the template `dividends_accrual.typ`.
#[derive(Serialize)]
struct StatementData<'a> {
    frame: Value,
    title: &'a str,
    number: &'a str,
    date: String,
    org: &'a Party,
    info: Vec<(&'a str, String)>,
    rows: Value,
    entries: Vec<String>,
    words: String,
    note: &'a str,
    signatures: [Value; 2],
}

/// Form data.
pub fn statement_data(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Value> {
    let org = ctx.organization(&doc.org, doc.date)?;
    let header = DividendsHeader::read_draft(&doc.header).strict()?;
    let totals = DividendsTotals::read_draft(&doc.totals).strict()?;
    // The tax on the withdrawn capital and пп. 170.5.5 ПКУ concern only a resident of Дія Сіті on
    // the special conditions.
    let special = special_on(&ctx.read(), &doc.org, doc.date)?;
    let data = StatementData {
        frame: data::document_frame(ctx, doc, TITLE),
        title: TITLE,
        number: &doc.number,
        date: format::date_long(doc.date),
        org: &org,
        info: decision(header, special),
        rows: participants(ctx, doc, &totals)?,
        entries: Correspondence::document(ctx, doc)?.lines(),
        words: words::words_uah(or_zero(totals.amount)),
        note: if special { NOTE_SPECIAL } else { NOTE },
        signatures: [
            data::head_signature("Керівник", &org),
            data::accountant_signature("", &org),
        ],
    };
    Ok(serde_json::to_value(&data)?)
}

/// The decision of the participants: the profit it distributes and the grounds of the rates.
fn decision(h: DividendsHeaderDraft, special: bool) -> Vec<(&'static str, String)> {
    let mut info = vec![("Рішення учасників", or_blank(h.decision))];
    if let Some(period) = h.profit_period {
        info.push(("Прибуток року", format!("{period} рік")));
    }
    let amounts = [
        (
            "Об'єкт оподаткування року прибутку (рядок 04 декларації)",
            h.profit_object,
        ),
        (
            "Виплачено з прибутку року поза програмою",
            h.profit_paid_outside.filter(|a| a.is_positive()),
        ),
        (
            "З них — з прибутку частини року на загальних умовах",
            h.profit_before_transition,
        ),
        (
            "Сума до розподілу",
            h.distributed.filter(|a| a.is_positive()),
        ),
    ];
    for (label, amount) in amounts {
        if let Some(amount) = amount {
            info.push((label, format::amount(amount)));
        }
    }
    let mut taxes = "утримуються під час нарахування (пп. 170.5.4 ПКУ)".to_string();
    if special && let Some(reason) = h.exemption_reason.filter(|r| !r.is_empty()) {
        taxes = format!("{taxes}; {reason}");
    }
    info.push(("Податки учасників — фізичних осіб", taxes));
    info
}

/// The statement by participant with its total.
fn participants(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    totals: &DividendsTotalsDraft,
) -> Result<Value> {
    let mut t = Table::new(vec![
        Col::center("№"),
        Col::text("Учасник", 4),
        // form-text: the column holds a participant's code: the РНОКПП of a person or the ЄДРПОУ of
        // a company
        Col::text("РНОКПП / ЄДРПОУ", 2),
        Col::number("Частка, %"),
        Col::number("Дивіденди"),
        Col::number("ПДФО"),
        Col::number("Військовий збір"),
        Col::number("До виплати"),
    ]);
    let money = |amount: Option<Amount>| format::amount(or_zero(amount));
    let names = ctx.names();
    let rows = doc.table_draft(DividendsTables::F.participants).strict()?;
    for (i, r) in rows.iter().enumerate() {
        t.row(vec![
            (i + 1).to_string(),
            names.get(&or_blank(r.counterparty)),
            participant_code(ctx, r.counterparty)?,
            or_blank(r.share.map(|s| format::decimal(s.value(), 0, 4))),
            money(r.amount),
            money(r.pdfo),
            money(r.military_levy),
            money(r.net),
        ]);
    }
    t.bold_row(vec![
        String::new(),
        "Разом".into(),
        String::new(),
        String::new(),
        money(totals.amount),
        money(totals.pdfo),
        money(totals.military_levy),
        money(totals.net),
    ]);
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok(t.to_json())
}

/// The РНОКПП or the ЄДРПОУ from the card of a participant.
fn participant_code(ctx: &PrintCtx<'_>, participant: Option<Ref<Counterparty>>) -> Result<String> {
    let Some(participant) = participant else {
        return Ok(String::new());
    };
    let Some(card) = ctx.read().catalog_item_opt(&participant.id())? else {
        return Ok(String::new());
    };
    Ok(or_blank(
        card.data_draft::<CounterpartyData>().strict()?.edrpou,
    ))
}

/// An amount of a draft; a blank one prints as zero, as the form shows it.
fn or_zero(amount: Option<Amount>) -> Amount {
    match amount {
        Some(amount) => amount,
        None => Amount::ZERO,
    }
}

impl PrintForm for DividendsStatement {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(DIVIDENDS_PRINT, TITLE)
            .document(<DividendsAccrual as module_sdk_ledger::typed::Kind>::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "розрахунок друкується з документа «Нарахування дивідендів»",
            ));
        };
        Ok(PrintSource::new(
            TEMPLATE,
            statement_data(ctx, doc)?,
            data::document_file_name(TITLE, doc),
        ))
    }
}
