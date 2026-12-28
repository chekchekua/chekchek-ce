//! «Звіт про використання коштів, наданих на відрядження або під звіт» — the default form of
//! «Авансовий звіт» (`cash.advance_report`).
//!
//! Source of the layout: the form approved by наказ Мінфіну від 28.09.2015 № 841 (у редакції наказу
//! Мінфіну від 09.05.2023 № 239, from 13.07.2023; a report dated earlier is printed with the
//! wording of the earlier redaction, «коштів, виданих…», by the norm `cash.advance_report_form`),
//! both sides:
//! * лицьовий бік: the tax agent (the organization) and its code, the accountable person and their
//!   РНОКПП, the purpose of the advance, the amounts (the previous advance or overspending, the
//!   sums received with «від кого, № та дата», spent, the remainder or overspending), the
//!   accounting entries (дебет, кредит, сума), the number of attached documents, «Звіт затверджено
//!   в сумі» with the amount in words and the director's signature, the line «Залишок унесений /
//!   Перевитрата видана … касовий ордер / платіжна інструкція № … від …», the tax on an unreturned
//!   excess (п. 164.5 ПКУ) and the signatures of the chief accountant and the accountable person;
//! * зворотний бік: the expenses («№ з/п», «Дата документа», «Кому, за що і на підставі якого
//!   документа понесено витрати», «Сума (грн, коп.)», «Дебет рахунка»), the total and the signature
//!   of the accountable person.
//!
//! Figures: the received sums are the issues (`accountable` register, +) since the employee's last
//! report or return; the previous advance is the balance before them; «витрачено» is the report
//! total (expenses with VAT + per diem). The return of the remainder (ПКО «Повернення підзвітної
//! суми») or the payout of the overspending (ВКО / списання «Видача під звіт») is looked up among
//! the posted documents of the employee on or after the report date.

use module_sdk_ledger::core_docs::OpeningBalance;
use module_sdk_ledger::kernel::{PrescribedBlank, SignatoryName};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{data, format, words};
use module_sdk_ledger::typed::KeyCond;
use module_sdk_ledger::typed::KeyFilter;
use module_sdk_ledger::typed::TypedRow;
use serde::Serialize;

use module_sdk_ledger::acc;
use module_sdk_ledger::accountable::AccountableRecord;
use module_sdk_ledger::cash::HolderKind;
use module_sdk_ledger::kinds::Employee;
use module_sdk_ledger::typed::{Currencies, FieldSet, Kind, Ref};

use crate::documents::advance_report::currency as report_currency;
use crate::documents::advance_report::model::{
    AdvanceReportHeader, AdvanceReportHeaderDraft, AdvanceReportKind, ExpenseLine,
};
use crate::documents::advance_report::per_diem::{PerDiem, per_diem};
use crate::documents::common::preview_bound;
use crate::documents::money_common::model::BankRequisites;
use crate::documents::money_common::shared::MoneyShared;
use crate::documents::money_common::{MoneyDocSpec, OP_KEY};
use crate::documents::{BANK_PAYMENT, BANK_RECEIPT, CASH_EXPENSE, CASH_RECEIPT};
use crate::model::ops::Op;
use crate::print::common::{date_quoted, employee, expect_document};
use crate::setup::norms::{
    ADVANCE_REPORT_FORM_BEFORE_841, ADVANCE_REPORT_REDACTION, AdvanceReportFormRedaction,
};

/// Code of the form.
pub const ADVANCE_REPORT_FORM: &str = "cash.advance_report";

const TEMPLATE: &str = include_str!("../../../../templates/advance_report.typ");

/// «Звіт про використання коштів, наданих на відрядження або під звіт».
pub struct AdvanceReportForm;

/// The title of the form in the redaction of наказ № 239 (from 13.07.2023).
const TITLE: &str =
    "Звіт про використання коштів / електронних грошей, виданих на відрядження або під звіт";

/// The title of the form in the earlier redactions (before 13.07.2023).
const TITLE_BEFORE_2023: &str = "Звіт про використання коштів, виданих на відрядження або під звіт";

/// The footnotes of the form.
const FOOTNOTES: [&str; 4] = [
    // form-text: the footnote of the advance report form, its own text about the payer's code, not
    // a detail of a party
    "Зазначається код ЄДРПОУ платника податку або реєстраційний (обліковий) номер платника податків, який присвоюється контролюючими органами, або реєстраційний номер облікової картки платника податків - фізичної особи.",
    "Серія (за наявності) та номер паспорта для фізичних осіб, які через свої релігійні переконання відмовились від прийняття реєстраційного номера облікової картки платника податків та повідомили про це відповідний контролюючий орган і мають відмітку у паспорті.",
    "Сума розраховується з урахуванням пункту 164.5 статті 164 розділу IV Податкового кодексу України.",
    "Ставка податку відповідно до пункту 167.1 статті 167 розділу IV Податкового кодексу України.",
];

/// The data of the template `advance_report.typ`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AdvanceReportData<'a> {
    frame: Value,
    form_ref: Vec<&'static str>,
    notice: Option<&'static str>,
    title: &'static str,
    number: &'a str,
    date: String,
    org_name: &'a str,
    org_code: &'a str,
    person: SignatoryName,
    person_code: &'a str,
    position: &'a str,
    purpose: String,
    previous: String,
    previous_overspent: String,
    /// The advances received: the document and the amount (negative for a reversed exchange
    /// difference).
    received: Vec<[String; 2]>,
    received_total: String,
    spent: String,
    remainder: String,
    overspent: String,
    /// The entries: debit, credit, amount.
    entries: Vec<[String; 3]>,
    attachments: String,
    approved: String,
    approved_words: String,
    settle: Settle,
    director: SignatoryName,
    accountant: SignatoryName,
    lines: Vec<Value>,
    total: String,
    footnotes: [&'static str; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    funds: Option<&'static str>,
}

/// The settlement of the remainder or the overspending of the advance.
#[derive(Serialize)]
struct Settle {
    kind: &'static str,
    amount: String,
    document: String,
    number: String,
    date: String,
}

/// The «ЗАТВЕРДЖЕНО» lines of the redaction (the amending order of 19.04.2016 is наказ № 350 від
/// 10.03.2016, unverified). Before 06.11.2015 (`None`: the form of наказ № 841 is not yet in force)
/// there are no lines, and the report is printed without the гриф, with the notice
/// [`ADVANCE_REPORT_FORM_BEFORE_841`].
fn form_ref(redaction: Option<AdvanceReportFormRedaction>) -> Vec<&'static str> {
    let Some(redaction) = redaction else {
        return Vec::new();
    };
    let mut lines = vec![
        "ЗАТВЕРДЖЕНО",
        "Наказ Міністерства фінансів України",
        "28 вересня 2015 року № 841",
    ];
    match redaction {
        AdvanceReportFormRedaction::Order841Of2015 => {}
        AdvanceReportFormRedaction::Order841Of2016 => lines.extend([
            "(у редакції наказу Міністерства фінансів України",
            "від 10 березня 2016 року № 350)",
        ]),
        AdvanceReportFormRedaction::Order841Of2023 => lines.extend([
            "(у редакції наказу Міністерства фінансів України",
            "від 09 травня 2023 року № 239)",
        ]),
    }
    lines
}

/// Rows «Одержано (від кого, № та дата)» on the form at least.
const RECEIVED_ROWS: usize = 3;

/// The accountable balance of the employee before the report: the previous advance (positive) or
/// overspending (negative) and the sums received since the last report or return.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Advance {
    pub previous: Amount,
    pub received: Vec<(String, Amount)>,
}

/// «з каси, видатковий касовий ордер № ВКО-000004 від 01.09.2026».
fn received_text(ctx: &PrintCtx<'_>, doc: &Document) -> Result<String> {
    let number = printed_number(doc)?;
    let what = match doc.doc_type.as_str() {
        "cash.expense" => "з каси, видатковий касовий ордер".to_string(),
        "cash.bank_payment" => "з поточного рахунку, платіжна інструкція".to_string(),
        other => ctx
            .app()
            .document_meta(other)
            .map(|m| m.label.clone())
            .unwrap_or_else(|| other.to_string()),
    };
    Ok(format!("{what} № {number} від {}", format::date(doc.date)))
}

/// The number the paper of a money document bears: the one the bank gave the payment
/// («Номер платіжного документа»), so that the report names the document of the bank statement;
/// the number of the program if it is not entered, and always for a cash order.
fn printed_number(doc: &Document) -> Result<String> {
    if ![BANK_PAYMENT.code, BANK_RECEIPT.code].contains(&doc.doc_type.as_str()) {
        return Ok(doc.number.clone());
    }
    let external = doc.header.read_or_default(BankRequisites::F.ext_number)?;
    Ok(match external.trim() {
        "" => doc.number.clone(),
        number => number.to_string(),
    })
}

pub(crate) fn advance(ctx: &PrintCtx<'_>, doc: &Document, emp: Id) -> Result<Advance> {
    let r = AccountableRecord::F;
    let q = MovementQuery::new(module_sdk_ledger::accountable::REGISTER, doc.org)
        .filter(DimFilter::new().dim(r.employee, &Ref::<Employee>::new(emp)))
        .through(preview_bound(doc))
        .exclude_recorder(doc.id);
    let mut moves = ctx.movements(&q)?;
    moves.sort_by_key(|m| (m.moment, m.id));
    // The sums received since the last decrease (a report or a return) of the balance
    // saturate: no return of the advance before: the movements from the first.
    let start = moves.iter().rposition(|m| m.sign < 0).map_or(0, |i| i + 1);
    let mut previous = Amount::ZERO;
    for m in &moves[..start] {
        let amount = m.row.amount(r.amount.name())?;
        if m.sign > 0 {
            previous += amount;
        } else {
            previous -= amount;
        }
    }
    let mut received = Vec::new();
    for m in &moves[start..] {
        let amount = m.row.amount(r.amount.name())?;
        let source = ctx.document(&m.recorder_id)?;
        if source.doc_type == OpeningBalance::CODE {
            previous += amount;
        } else {
            received.push((received_text(ctx, &source)?, amount));
        }
    }
    // The report reverses the differences of the former rule in the advance it spends.
    if let Some(outcome) = report_currency::outcome(ctx, doc)?
        && !outcome.reversed.is_zero()
    {
        received.push((
            "сторно курсової різниці (витрати — за курсом дня видачі)".to_string(),
            -outcome.reversed,
        ));
    }
    Ok(Advance { previous, received })
}

/// The posted document that returned the remainder (`incoming`) or paid out the overspending:
/// (`касовий ордер` / `платіжна інструкція`, number, date).
fn settlement(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    emp: Id,
    amount: Amount,
    incoming: bool,
) -> Result<Option<(String, String, String)>> {
    let (specs, op): ([&MoneyDocSpec; 2], Op) = if incoming {
        ([&CASH_RECEIPT, &BANK_RECEIPT], Op::AccountableReturn)
    } else {
        ([&CASH_EXPENSE, &BANK_PAYMENT], Op::AccountableIssue)
    };
    let mut f = DocFilter {
        org: Some(doc.org),
        types: Some(specs.iter().map(|s| s.code.to_string()).collect()),
        from: Some(doc.date),
        status: Some(DocStatus::Posted),
        ascending: true,
        ..Default::default()
    };
    f.where_.push(MoneyShared::K.employee.is(emp));
    // The operation of a cash document and of a bank document: each has its own kind, under one
    // key, «operation».
    f.where_
        .push(KeyFilter::named(OP_KEY, KeyCond::Eq(json!(op.code()))));
    for d in ctx.all_documents(&f)? {
        let Some(spec) = specs.iter().find(|s| s.code == d.doc_type) else {
            continue;
        };
        if d.header.get_amount(spec.amount_field().name())? == amount {
            let kind = match spec.holder {
                HolderKind::Cash => "касовий ордер",
                HolderKind::Bank => "платіжна інструкція",
            };
            return Ok(Some((
                kind.to_string(),
                printed_number(&d)?,
                format::date(d.date),
            )));
        }
    }
    Ok(None)
}

/// One line of the back side.
fn expense_text(ctx: &PrintCtx<'_>, row: &ExpenseLine) -> Result<String> {
    let mut parts = vec![row.description.clone()];
    if let Some(cp) = row.counterparty {
        parts.push(ctx.repr(&cp.id().to_string())?);
    }
    if let Some(number) = row.doc_number.as_deref().filter(|n| !n.is_empty()) {
        parts.push(format!("документ № {number}"));
    }
    if let Some(cur) = row.amount_cur {
        parts.push(format!(
            "{} {}",
            format::amount(cur.amount()),
            cur.currency()
        ));
    }
    // saturate: a blank field of a draft prints as zero, as the form shows it
    let vat = row.vat_amount.unwrap_or(Amount::ZERO);
    if vat.is_positive() {
        parts.push(format!("у т. ч. ПДВ {}", format::amount(vat)));
    }
    Ok(parts
        .into_iter()
        .filter(|p| !p.trim().is_empty())
        .collect::<Vec<_>>()
        .join("; "))
}

impl PrintForm for AdvanceReportForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(ADVANCE_REPORT_FORM, TITLE)
            .document(AdvanceReportKind::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let short = "Авансовий звіт";
        let doc = expect_document(input, short)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let header =
            AdvanceReportHeader::read_draft_in(&doc.header, &Currencies::of(ctx)).strict()?;
        let accountable = header.employee.map(|r| r.id());
        let person = employee(ctx, header.employee)?;

        let rows = report_currency::lines(ctx, doc)?;
        let entries = merged_entries(ctx, doc)?;
        let back = back_side(ctx, doc, &header, &rows, &Debits::of(&entries))?;

        // The redaction of the form on the report date: before 13.07.2023 it says «коштів,
        // виданих…» instead of «коштів / електронних грошей» of наказ № 239. The issue and return
        // documents keep their chekchek names (the bank document was «платіжне доручення» before
        // the Закон № 1591-IX, unverified).
        let redaction = ADVANCE_REPORT_REDACTION.on(ctx, doc.date)?;
        let earlier = !redaction.is_some_and(AdvanceReportFormRedaction::is_2023);

        let advance = match accountable {
            Some(employee) => advance(ctx, doc, employee)?,
            None => Advance {
                previous: Amount::ZERO,
                received: Vec::new(),
            },
        };
        let received_total: Amount = advance.received.iter().map(|(_, amount)| *amount).sum();
        let balance = advance.previous + received_total - back.spent;
        let remainder = balance.max_of(Amount::ZERO);
        let overspent = (-balance).max_of(Amount::ZERO);
        let blank = |a: Amount| format::amount_or_blank(a);
        let data = AdvanceReportData {
            frame: data::document_frame(ctx, doc, short),
            form_ref: form_ref(redaction),
            notice: redaction
                .is_none()
                .then_some(ADVANCE_REPORT_FORM_BEFORE_841),
            title: if earlier { TITLE_BEFORE_2023 } else { TITLE },
            number: &doc.number,
            date: date_quoted(doc.date),
            org_name: &org.full_name,
            org_code: &org.code,
            person: SignatoryName::on_blank(&person.name, PrescribedBlank::AdvanceReport),
            person_code: &person.rnokpp,
            position: &person.position,
            // saturate: a report with no advance purpose prints that line blank
            purpose: header.purpose.clone().unwrap_or_default(),
            previous: blank(advance.previous.max_of(Amount::ZERO)),
            previous_overspent: blank((-advance.previous).max_of(Amount::ZERO)),
            received: received_rows(&advance),
            received_total: blank(received_total),
            spent: format::amount(back.spent),
            remainder: blank(remainder),
            overspent: blank(overspent),
            entries,
            attachments: attachments(rows.len()),
            approved: format::amount(back.spent),
            approved_words: words::words_uah(back.spent),
            settle: settle(ctx, doc, accountable, remainder, overspent)?,
            // The front of the blank captions the names «(прізвище, ім'я, по батькові (за
            // наявності))», so they are full names (the norm of the form); the back has only the
            // signature.
            director: SignatoryName::on_blank(&org.director, PrescribedBlank::AdvanceReport),
            accountant: SignatoryName::on_blank(&org.accountant, PrescribedBlank::AdvanceReport),
            lines: back.lines,
            total: format::amount(back.spent),
            footnotes: FOOTNOTES,
            // The wording of the earlier redactions (the data of a report in the redaction of наказ
            // № 239 stay unchanged).
            funds: earlier.then_some("коштів"),
        };
        let data = serde_json::to_value(&data)?;
        Ok(
            PrintSource::new(TEMPLATE, data, data::document_file_name(short, doc))
                .with_file("/cash.typ", crate::print::common::CASH_TYP),
        )
    }
}

/// The back side of the form: the lines of the expenses and their total.
struct BackSide {
    lines: Vec<Value>,
    spent: Amount,
}

/// The accounts that the entries of the report debit, each once.
struct Debits(Vec<String>);

impl Debits {
    /// Of the merged entries of the front: debit, credit, amount.
    fn of(entries: &[[String; 3]]) -> Self {
        let mut codes: Vec<String> = Vec::new();
        for [debit, ..] in entries {
            if !codes.contains(debit) {
                codes.push(debit.clone());
            }
        }
        Debits(codes)
    }

    /// «Дебет рахунка» of a row whose expense account is `account`. Under the policy «Класи 8 і 9»
    /// the entry debits 84, and the closing of the month writes it off to the account of the row
    /// (Інструкція № 291, клас 8): «84 → 93», so that the back names the debit of the front.
    fn row(&self, account: &str) -> String {
        let elements: Vec<&str> = self
            .0
            .iter()
            .map(String::as_str)
            .filter(|a| a.starts_with('8'))
            .collect();
        if elements.is_empty() || self.0.iter().any(|a| a == account) {
            return account.to_string();
        }
        format!("{} → {account}", elements.join(", "))
    }
}

/// The expenses with VAT, then the per diem.
fn back_side(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    header: &AdvanceReportHeaderDraft,
    rows: &[ExpenseLine],
    debits: &Debits,
) -> Result<BackSide> {
    let mut lines: Vec<Value> = Vec::new();
    let mut spent = Amount::ZERO;
    for row in rows {
        spent += row.amount;
        lines.push(json!([
            (lines.len() + 1).to_string(),
            date_or_blank(row.doc_date),
            expense_text(ctx, row)?,
            format::amount(row.amount),
            debits.row(row.expense.account.code()),
        ]));
    }

    let mut per_diem = per_diem(ctx, doc)?;
    // The per diem of a report in the currency of the advance is the one its posting took.
    let of_advance = header.currency.is_some();
    if of_advance && let Some(amount) = header.per_diem_amount {
        per_diem.amount = amount;
    }
    if per_diem.amount.is_positive() {
        spent += per_diem.amount;
        let account = match &header.per_diem_expense {
            Some(address) => address.account.code(),
            None => acc::ADMINISTRATIVE_EXPENSES.code(),
        };
        lines.push(json!([
            (lines.len() + 1).to_string(),
            date_or_blank(header.trip_to),
            per_diem_text(header, &per_diem),
            format::amount(per_diem.amount),
            debits.row(account),
        ]));
    }
    Ok(BackSide { lines, spent })
}

/// A date of the form; a blank one is left to be filled in by hand.
fn date_or_blank(date: Option<Date>) -> String {
    match date {
        Some(date) => format::date(date),
        None => String::new(),
    }
}

/// The line of the per diem: the dates of the trip, the days and the rate of a day.
fn per_diem_text(header: &AdvanceReportHeaderDraft, per_diem: &PerDiem) -> String {
    let trip = match (header.trip_from, header.trip_to) {
        (Some(from), Some(to)) => format!(" за період {}", format::date_range(from, to)),
        _ => String::new(),
    };
    let days = per_diem.days.get();
    let rate = format::amount(per_diem.rate);
    let Some(abroad) = &per_diem.abroad else {
        return format!("Добові{trip}: {days} дн. × {rate} грн");
    };
    if header.currency.is_some() {
        return format!(
            "Добові (відрядження за кордон){trip}: {days} дн. × {} {} за курсом дня видачі авансу",
            format::amount(abroad.rate_cur.amount()),
            abroad.currency,
        );
    }
    let fx_rate = match abroad.fx_rate {
        Some(fx) => format::rate(fx.rate()),
        // The check of the report refuses a trip without the rate; a draft prints it blank.
        None => String::new(),
    };
    format!(
        "Добові (відрядження за кордон){trip}: {days} дн. × {} {} за курсом НБУ {fx_rate} = {rate} грн за день",
        format::amount(abroad.rate_cur.amount()),
        abroad.currency,
    )
}

/// The sums received, with blank rows up to [`RECEIVED_ROWS`].
fn received_rows(advance: &Advance) -> Vec<[String; 2]> {
    let mut rows: Vec<[String; 2]> = advance
        .received
        .iter()
        .map(|(source, amount)| [source.clone(), format::amount(*amount)])
        .collect();
    while rows.len() < RECEIVED_ROWS {
        rows.push([String::new(), String::new()]);
    }
    rows
}

/// The entries of the report, merged per pair of accounts: debit, credit, amount.
fn merged_entries(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Vec<[String; 3]>> {
    let mut merged: Vec<(String, String, Amount)> = Vec::new();
    for entry in ctx.document_entries(doc)? {
        let same = merged
            .iter_mut()
            .find(|(dr, cr, _)| *dr == entry.dr && *cr == entry.cr);
        match same {
            Some((_, _, amount)) => *amount += entry.amount,
            None => merged.push((entry.dr.clone(), entry.cr.clone(), entry.amount)),
        }
    }
    Ok(merged
        .into_iter()
        .map(|(dr, cr, amount)| [dr, cr, format::amount(amount)])
        .collect())
}

/// «3 документи»; blank for a report without rows.
fn attachments(count: usize) -> String {
    if count == 0 {
        return String::new();
    }
    format!(
        "{count} {}",
        words::plural(count, ["документ", "документи", "документів"])
    )
}

/// The line «Залишок унесений / Перевитрата видана» with the document that settled it; its details
/// are blank while there is none.
fn settle(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    accountable: Option<Id>,
    remainder: Amount,
    overspent: Amount,
) -> Result<Settle> {
    let (kind, amount) = if overspent.is_positive() {
        ("overspent", overspent)
    } else {
        ("remainder", remainder)
    };
    let settled = match accountable {
        Some(employee) if amount.is_positive() => {
            settlement(ctx, doc, employee, amount, remainder.is_positive())?
        }
        _ => None,
    };
    let (document, number, date) =
        settled.unwrap_or_else(|| (String::new(), String::new(), String::new()));
    Ok(Settle {
        kind,
        amount: format::amount_or_blank(amount),
        document,
        number,
        date,
    })
}
