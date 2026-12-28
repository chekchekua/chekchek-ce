//! `hr.transfer_order` — «Наказ про переведення (переміщення)», document `hr.transfer`. Standard
//! forms of transfer orders are no longer approved (П-5 … of the order № 489 cover hire, vacation,
//! dismissal and the timesheet only), so the order has the mandatory details of a document (ст. 9
//! Закону № 996-XIV) and follows ДСТУ 4163:2020; the layout is marked «(перевірити)» until checked.
//!
//! Content: the kind of the transfer (ч. 1, 2, 3 ст. 32, ст. 33, 34 КЗпП), the employee with the
//! personnel number, the terms before (the HR orders without this one,
//! [`Timeline::load_excluding`]) and after (the order; empty fields keep the terms in force), the
//! dates (the end date for a temporary transfer), the consent of the employee (ч. 1 ст. 32 КЗпП) or
//! the notice of a change of essential terms (ч. 3 ст. 32), and the basis; the signatures of the
//! head, the employee's acknowledgement, the executor and the HR officer.

use crate::domain::text::OrBlank;
use crate::hr::print::common::data_value;
use chrono::NaiveDate;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::{
    data,
    data::{Align, Col, Table},
};
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::typed::{AnyDocRef, TypedRow};
use serde::Serialize;

use crate::hr::documents::common::TermsFields;
use crate::hr::documents::hr_transfer::{HrTransferHeader, TransferKind};
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::work_rate::WorkRate;
use crate::hr::print::common::{executor, hr_officer, schedule_name, unverified};
use crate::hr::queries::employment::{Terms, Timeline, doc_types};
use crate::print::common::{
    date_quoted, expect_document, head_signature, org_block, person, position_text, rate_text,
    salary_text, source, terms_on,
};

pub const TRANSFER_ORDER: &str = "hr.transfer_order";

const TEMPLATE: &str = include_str!("../../../../../templates/transfer_order.typ");

/// The verb of the order for each transfer kind.
fn order_verb(kind: TransferKind) -> &'static str {
    match kind {
        TransferKind::Move => "Перемістити",
        TransferKind::Temp => "Тимчасово перевести",
        TransferKind::Conditions => "Змінити істотні умови праці",
        TransferKind::SalaryChange => "Змінити умови оплати праці",
        // Not printed by this form: the kind has an accounting note ([`super::expense_note`]).
        TransferKind::ExpenseAccount => "",
        TransferKind::Transfer => "Перевести",
    }
}

/// The consent line. A transfer needs the consent of the employee (ч. 1 ст. 32 КЗпП); a move does
/// not (ч. 2 ст. 32); a change of essential terms needs a notice two months ahead (ч. 3 ст. 32;
/// under martial law, not later than the day the terms are introduced, ч. 2 ст. 3 Закону
/// № 2136-IX). Under martial law a transfer without consent (a temporary one too, without the
/// one-month limit of ч. 2 ст. 33 КЗпП) is allowed only on the grounds of ч. 1 ст. 3 Закону
/// № 2136-IX, with pay not below the previous average.
fn consent_text(kind: TransferKind, consent: bool, notice: Option<NaiveDate>) -> String {
    match kind {
        TransferKind::Move => {
            "не потрібна: переміщення без зміни трудової функції (ч. 2 ст. 32 КЗпП)".into()
        }
        TransferKind::Conditions => match notice {
            Some(n) => format!(
                "працівника повідомлено про зміну істотних умов праці {} (ч. 3 ст. 32 КЗпП)",
                format::date(n)
            ),
            None => "повідомлення про зміну істотних умов праці (ч. 3 ст. 32 КЗпП)".into(),
        },
        TransferKind::SalaryChange | TransferKind::ExpenseAccount => String::new(),
        TransferKind::Transfer | TransferKind::Temp if consent => {
            "отримано (заява працівника)".into()
        }
        TransferKind::Transfer | TransferKind::Temp => "не отримано".into(),
    }
}

fn terms_cells(ctx: &ReadCtx<'_>, org: &Id, t: &Terms) -> Result<[String; 5]> {
    let division = crate::hr::print::common::item_name(ctx, t.division)?;
    let (position, code) = position_text(ctx, t.position)?;
    let position = if code.is_empty() {
        position
    } else {
        format!("{position} (код КП {code})")
    };
    Ok([
        division,
        position,
        salary_text(t.salary, t.hourly),
        rate_text(t.rate.value()),
        schedule_name(ctx, org, t.schedule.map(Ref::new))?,
    ])
}

/// «Наказ про переведення (переміщення)».
pub struct TransferOrder;

/// The data for the transfer order template.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct TransferOrderData {
    frame: Value,
    org: Value,
    number: String,
    date: String,
    subtitle: String,
    verb: &'static str,
    kind: String,
    employee: Value,
    terms: Value,
    from: String,
    to: String,
    temp: bool,
    return_text: String,
    consent: String,
    indexation: String,
    part_time: String,
    basis: String,
    head: Value,
    signatures: Vec<Value>,
}

/// п. 5 Порядку № 1078: the month of a raise of the salary is the base of the indexation.
const INDEXATION_RAISE: &str = "У місяці підвищення окладу індекс споживчих цін приймається за 100 відсотків (п. 5 Порядку проведення індексації грошових доходів населення, затвердженого постановою КМУ від 17.07.2003 № 1078)";

fn part_time_text(rate: WorkRate) -> String {
    if WorkRate::new(rate.value()) < WorkRate::FULL {
        format!("неповний робочий час ({} ставки)", rate_text(rate.value()))
    } else {
        String::new()
    }
}

/// The day after the last day of a temporary transfer.
fn return_text(end: NaiveDate) -> String {
    format!(
        "З {} діють умови праці, що були до переведення",
        format::date(dates::next_day(end))
    )
}

/// The terms by the order; its empty fields keep the terms in force.
fn terms_after(doc: &Document, before: &Terms) -> Result<Terms> {
    let (f, terms, h) = (HrTransferHeader::F, TermsFields::F, &doc.header);
    let salary = h.read(terms.salary)?;
    let rate = h.read(terms.work_rate)?;
    let position = h.read(terms.position)?.map(|r| r.id());
    let division = h.read(terms.division)?.map(|r| r.id());
    let schedule = h.read(f.work_schedule)?.map(|r| r.id());
    Ok(Terms {
        // saturate: a blank salary of the order keeps the salary in force
        salary: salary.unwrap_or(before.salary),
        // saturate: a blank rate of the order keeps the rate in force
        rate: rate.unwrap_or(before.rate),
        position: position.or(before.position),
        division: division.or(before.division),
        schedule: schedule.or(before.schedule),
        expense_account: None,
        hourly: before.hourly,
        expense_item: before.expense_item,
        dims: before.dims.clone(),
    })
}

/// The terms «було / стало» with a mark on those that change.
fn change_table(ctx: &PrintCtx<'_>, org: &Id, before: &Terms, after: &Terms) -> Result<Value> {
    let was = terms_cells(ctx, org, before)?;
    let now = terms_cells(ctx, org, after)?;
    let mut t = Table::new(vec![
        Col::text("Умови праці", 1),
        Col::text("Було", 2),
        Col::text("Стало", 2),
        Col::fixed("Зміна", 16, Align::Center),
    ]);
    let labels = [
        "Структурний підрозділ",
        "Посада (професія)",
        "Посадовий оклад (тарифна ставка)",
        "Ставка",
        "Графік роботи",
    ];
    for ((label, was), now) in labels.into_iter().zip(was).zip(now) {
        let change = if was == now { "" } else { "змінено" };
        t.row(vec![label.to_string(), was, now, change.to_string()]);
    }
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok(t.to_json())
}

impl PrintForm for TransferOrder {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(TRANSFER_ORDER, "Наказ про переведення (переміщення)")
            .document(doc_types::TRANSFER)
            .default_form()
    }

    /// Every kind but the change of the account of the wages alone, which takes no order.
    fn applies(&self, _ctx: &PrintCtx<'_>, doc: &Document) -> Result<bool> {
        Ok(!super::expense_note::replaces_order(doc)?)
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, "Наказ про переведення (переміщення)")?;
        let title = "Наказ про переведення (переміщення)";

        // A draft prints too: the fields are read one by one.
        let f = HrTransferHeader::F;
        let emp = Employee::load(ctx, &doc.header.read_req(f.employee)?.id())?;
        let effective = doc.header.read_req(f.effective_date)?;
        let kind = TransferKind::or_default(doc.header.read(f.kind)?);

        // The terms before: the orders without this one.
        let tl = Timeline::load_excluding(ctx, &doc.org, &emp, Some(AnyDocRef(doc.id)))?;
        let before = terms_on(&tl, &emp, dates::prev_day(effective));
        let after = terms_after(doc, &before)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let terms = change_table(ctx, &doc.org, &before, &after)?;
        let end = doc
            .header
            .read(f.end_date)?
            .filter(|_| kind == TransferKind::Temp);
        let consent = doc.header.read(f.consent)?.is_some_and(|b| b);
        let notice = doc.header.read(f.notice_date)?;
        let raise = doc.header.read(f.indexation_raise)?.is_some_and(|b| b);
        let mut signatures = vec![executor(ctx, "Виконавець")];
        signatures.push(hr_officer(
            ctx,
            &doc.org,
            doc.date,
            "Працівник кадрової служби",
        )?);
        let data = data_value(&TransferOrderData {
            frame: data::document_frame(ctx, doc, title),
            org: org_block(&org),
            number: doc.number.clone(),
            date: format::date(doc.date),
            subtitle: unverified("Довільна форма (ст. 9 Закону № 996-XIV, ДСТУ 4163:2020)"),
            verb: order_verb(kind),
            kind: (kind.label()).to_string(),
            employee: person(ctx, &emp, &before)?,
            terms,
            from: date_quoted(effective),
            to: end.map(date_quoted).or_blank(),
            temp: kind == TransferKind::Temp,
            return_text: end.map(return_text).or_blank(),
            consent: consent_text(kind, consent, notice),
            indexation: if raise && after.salary > before.salary {
                INDEXATION_RAISE.to_string()
            } else {
                String::new()
            },
            part_time: part_time_text(after.rate),
            basis: doc.header.read_or_default(f.basis)?,
            head: head_signature(&org),
            signatures,
        });
        Ok(source(TEMPLATE, data, data::document_file_name(title, doc)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbs_and_consent_by_kind() {
        assert_eq!(order_verb(TransferKind::Transfer), "Перевести");
        assert_eq!(order_verb(TransferKind::Temp), "Тимчасово перевести");
        assert_eq!(
            consent_text(TransferKind::Transfer, true, None),
            "отримано (заява працівника)"
        );
        assert!(consent_text(TransferKind::Move, false, None).contains("ч. 2 ст. 32 КЗпП"));
        assert!(
            consent_text(TransferKind::Conditions, false, "2026-09-01".parse().ok())
                .contains("01.09.2026")
        );
    }
}
