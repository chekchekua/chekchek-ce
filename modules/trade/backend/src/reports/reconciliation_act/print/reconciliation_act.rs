//! «Акт звірки взаєморозрахунків»: the default print form of the report `trade.reconciliation_act`.
//!
//! The usual two-sided layout of the act: the left half of the table holds the organization's data
//! (filled from the report: opening balance, documents with debit and credit, turnovers, closing
//! balance), and the right half is left blank for the counterparty to fill in from its own books.
//! Below the table come the closing balance in words, in favour of the creditor party, and then the
//! signatures of the director and the chief accountant of each party.
//!
//! Mandatory details (Art. 9 of Law 996-XIV): the title, the date (the end of the period), both
//! parties with codes and addresses, the content (the documents and amounts of the period),
//! positions and names of the responsible persons with places to sign.
//!
//! Printed in Ukrainian, English (Statement of Account Reconciliation, for an auditor; it is not a
//! primary document, so any language will do) or both; the default is «Мова документів» of the
//! contract or the counterparty. A currency act (the report has `curDebit`) is printed in
//! landscape: our side in the currency of the contract and in hryvnias, the counterparty's side in
//! the currency, and the closing balance in both.

use chrono::NaiveDate;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::generic::report_cell;
use module_sdk_ledger::print::{format, lang};
use module_sdk_ledger::report::{ColumnKey, Drill};

use crate::documents::codes;
use crate::print::common::{
    act_signatures_in, contract_item_en, printed_type_name, under_contract,
};
use crate::reports::RECONCILIATION_ACT;
use crate::reports::reconciliation_act::{
    ActScope, ActTotals, CREDIT, CUR_CREDIT, CUR_DEBIT, DATE, DEBIT, DOCUMENT,
};
use module_sdk_ledger::kernel::{CurAmount, Currency};

/// Code of the form.
pub const RECONCILIATION_ACT_FORM: &str = "trade.reconciliation_act";

const TEMPLATE: &str = include_str!("../../../../templates/reconciliation_act.typ");

const TITLE: &str = "Акт звірки взаєморозрахунків";
const TITLE_EN: &str = "Statement of Account Reconciliation";

/// «Акт звірки взаєморозрахунків».
pub struct ReconciliationActForm;

/// The short name of a document type in the act, as (Ukrainian, English). It names the operation
/// rather than the full title of the document, so that a reference fits one line of the narrow
/// «Документ» column (the date has its own column, and the side of the amount shows the direction).
/// Other types get their type label.
fn act_type_name(ctx: &PrintCtx<'_>, doc_type: &str) -> (String, String) {
    let short = match doc_type {
        codes::SALES_INVOICE => ("Продаж", "Sale"),
        codes::PURCHASE_RECEIPT => ("Надходження", "Purchase"),
        codes::CUSTOMER_RETURN | codes::SUPPLIER_RETURN => ("Повернення", "Return"),
        codes::SALES_ADJUSTMENT => ("Коригування ціни", "Price adjustment"),
        codes::DEBT_OFFSET => ("Взаємозалік", "Offset"),
        codes::CUSTOMER_INVOICE | codes::SUPPLIER_INVOICE => ("Рахунок", "Invoice"),
        // The money documents of the bank and the cash desk (`Cap::MONEY`).
        money if module_sdk_ledger::caps::is_money_document(ctx.app(), money) => {
            ("Оплата", "Payment")
        }
        // The English name of any other document is not known here, so it prints as «Document»
        // rather than its Ukrainian name in Latin letters («Zakryttia misiatsia»); the report text
        // after the number says what it is («(exchange difference)»).
        other => return (printed_type_name(ctx, other), "Document".to_string()),
    };
    (short.0.to_string(), short.1.to_string())
}

/// The document cell of an act row: «Продаж № РН-000001» (the date has its own column), or the
/// report text when the row has no document. Written in the language `l`: «Sale No. RN-000001»,
/// «Продаж / Sale № РН-000001».
fn row_document(ctx: &PrintCtx<'_>, l: PrintLanguage, row: &ReportRow) -> Result<String> {
    let text = document_text(row);
    let Some(Drill::Document { id }) = row.drill.get(DOCUMENT.key()) else {
        return Ok(text);
    };
    let Some(doc) = ctx.document_opt(id)? else {
        return Ok(text);
    };
    let (uk, en) = act_type_name(ctx, &doc.doc_type);
    let name = lang::t(l, &uk, &en);
    Ok(if doc.number.is_empty() {
        name
    } else if l == PrintLanguage::En {
        format!("{name} No. {}", lang::number_en(&doc.number))
    } else {
        format!("{name} № {}", doc.number)
    })
}

/// The text of a report row's «Документ» column.
fn document_text(row: &ReportRow) -> String {
    row.cells
        .get(DOCUMENT.key())
        .and_then(Value::as_str)
        // saturate: a row without a document text prints blank
        .unwrap_or_default()
        .to_string()
}

/// The English labels of the report's total rows.
fn total_label(l: PrintLanguage, uk: &str) -> String {
    let en = match uk {
        "Сальдо на початок періоду" => "Opening balance",
        "Обороти за період" => "Turnover for the period",
        "Сальдо на кінець періоду" => "Closing balance",
        _ => uk,
    };
    lang::t(l, uk, en)
}

/// Debit and credit of a row of the act (`dr`, `cr` — the keys of the hryvnia or the currency
/// columns). A balance row («Сальдо на початок / кінець періоду») always shows its amount,
/// «0,00» in the debit column for a zero balance; other rows leave zero amounts blank.
fn row_amounts(
    l: PrintLanguage,
    row: &ReportRow,
    balance: bool,
    dr: &ColumnKey<Amount>,
    cr: &ColumnKey<Amount>,
) -> (String, String) {
    let (debit, credit) = (row.amount_of(dr.key()), row.amount_of(cr.key()));
    if balance && debit.is_zero() && credit.is_zero() {
        return (lang::amount(l, Amount::ZERO), String::new());
    }
    (
        lang::amount_or_blank(l, debit),
        lang::amount_or_blank(l, credit),
    )
}

/// «2 000,00 грн» / «2 000,00 USD».
fn money(amount: CurAmount) -> String {
    let currency = amount.currency();
    let cur = if currency.is_foreign() {
        currency.as_str()
    } else {
        "грн"
    };
    format!("{} {cur}", format::amount(amount.amount()))
}

/// «2,000.00 UAH» / «2,000.00 USD» — in an English sentence.
fn money_en(amount: CurAmount) -> String {
    format!(
        "{} {}",
        format::amount_en(amount.amount()),
        amount.currency().as_str()
    )
}

/// The closing balance as a sentence: in favour of whom and how much — in the currency of the
/// contract and in hryvnias for a currency act. (Ukrainian, English).
fn conclusion(
    org: &Party,
    cp: &Party,
    to: NaiveDate,
    closing: Amount,
    cur: Option<CurAmount>,
) -> (String, String) {
    let date = format::date(to);
    // saturate: an act in hryvnias: the closing balance is the main amount
    let main = cur.unwrap_or(CurAmount::uah(closing));
    if main.is_zero() && closing.is_zero() {
        return (
            format!("За даними {} на {date} заборгованість відсутня.", org.name),
            format!(
                "According to the records of {} as of {date}, there is no outstanding balance.",
                org.name_en
            ),
        );
    }
    let creditor_is_org = if main.is_zero() {
        closing.is_positive()
    } else {
        main.amount().is_positive()
    };
    let (creditor, creditor_en) = if creditor_is_org {
        (&org.name, &org.name_en)
    } else {
        (&cp.name, &cp.name_en)
    };
    let sum = CurAmount::new(main.amount().abs(), main.currency());
    let (words_uk, words_en) = lang::words_lower(sum);
    let mut uk = format!(
        "За даними {} на {date} заборгованість на користь {creditor} становить {} ({words_uk})",
        org.name,
        money(sum),
    );
    let mut en = format!(
        "According to the records of {} as of {date}, the balance due to {creditor_en} is {} \
         ({words_en})",
        org.name_en,
        money_en(sum),
    );
    if cur.is_some() {
        let recorded = CurAmount::uah(closing.abs());
        uk.push_str(&format!(", що в обліку становить {}", money(recorded)));
        en.push_str(&format!(", recorded as {}", money_en(recorded)));
    }
    uk.push('.');
    en.push('.');
    (uk, en)
}

impl PrintForm for ReconciliationActForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(RECONCILIATION_ACT_FORM, "Акт звірки взаєморозрахунків")
            .report(RECONCILIATION_ACT)
            .default_form()
            // Statement of Account Reconciliation for an auditor or a nonresident; not
            // a primary document (it records no operation), any language
            .multilingual()
    }

    fn default_language(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintLanguage> {
        let PrintInput::Report { params, .. } = input else {
            return Ok(PrintLanguage::Uk);
        };
        let p = module_sdk_ledger::report::params_object(params)?;
        module_sdk_ledger::print_party::document_language(
            ctx,
            p.get_id("counterparty")?
                .map(module_sdk_ledger::typed::Ref::new),
            p.get_id("contract")?
                .map(module_sdk_ledger::typed::Ref::new),
        )
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Report { params, result, .. } = input else {
            return Err(Error::internal(
                "«Акт звірки взаєморозрахунків» друкується зі звіту",
            ));
        };
        let l = ctx.language();
        // The currency of the act is that of its contract (or of every contract of the period):
        // this is the report's own rule, not the label of a column.
        let scope = ActScope::of(ctx, params)?;
        let (from, to, currency) = (scope.from, scope.to, scope.currency);
        // saturate: an act without a currency is in hryvnias
        let act_currency = currency.unwrap_or(Currency::UAH);
        let org = organization_of(ctx, &scope, act_currency)?;
        let cp = ctx.party(&scope.counterparty.id(), to)?;
        let (contract, contract_en) = match scope.contract {
            Some(contract) => {
                let item = ctx.catalog_item(&contract.id())?;
                // By its number and date, as the English part.
                let uk = module_sdk_ledger::core_catalogs::contract_caption_of(&item)?;
                (uk, contract_item_en(&item)?)
            }
            None => (String::new(), String::new()),
        };
        let rows = act_rows(ctx, l, result, currency.is_some())?;
        let (closing, cur_closing) = closing_balance(result, currency)?;

        let both = |(uk, en): (String, String)| lang::text_value(lang::paragraphs(l, uk, en));

        let (period, period_en) = period(from, to);
        let (subject, subject_en) = subject(&org, &cp, &contract, &contract_en);
        let currency_line = currency.map(|c| {
            lang::t(
                l,
                &format!("у валюті договору ({c}) і в гривні"),
                &format!("in the currency of the contract ({c}) and in hryvnias (UAH)"),
            )
        });
        let caption = match l {
            PrintLanguage::En => TITLE_EN,
            // The bilingual act keeps the Ukrainian caption of the frame, as its footer keeps the
            // Ukrainian name of the counterparty.
            PrintLanguage::Uk | PrintLanguage::UkEn => TITLE,
        };
        let footer = format!(
            "{}, {}",
            if l == PrintLanguage::En {
                &cp.name_en
            } else {
                &cp.name
            },
            format::date_range(from, to)
        );
        let (header, their_header) = headers(l, currency);
        let data = json!({
            "frame": lang::report_frame(l, &format!("{caption}, {footer}"), currency.is_some()),
            "title": TITLE,
            "titles": lang::paragraphs(l, TITLE.to_string(), TITLE_EN.to_string()),
            "period": lang::lines(l, &period, &period_en),
            "subject": lang::lines(l, &subject, &subject_en),
            "currencyLine": currency_line,
            "date": format::date(to),
            "org": org,
            "counterparty": cp,
            "parties": [
                [lang::t(l, "Сторона 1", "Party 1"), &org],
                [lang::t(l, "Сторона 2", "Party 2"), &cp],
            ],
            "preamble": both(preamble(&org, &cp, &period, &period_en)),
            "ourSide": our_side(l, &org, currency),
            "theirSide": their_side(l, &cp, currency),
            "header": header,
            "theirHeader": their_header,
            "currency": currency.map(|c| c.as_str().to_string()),
            "rows": rows,
            "conclusion": both(conclusion(&org, &cp, to, closing, cur_closing)),
            "theirConclusion": both(blank_conclusion(&cp, to, currency)),
            "signatures": act_signatures_in(
                l,
                (&format!("Від {}", org.name), &format!("For {}", org.name_en)),
                &org,
                (&format!("Від {}", cp.name), &format!("For {}", cp.name_en)),
                &cp,
            ),
        });
        Ok(PrintSource::new(TEMPLATE, data, file_name(l, &cp, to)))
    }
}

/// The details of the organization with the bank account of the contract, otherwise with the first
/// current account in the currency of the act (if there is none, the act has no bank account).
fn organization_of(ctx: &PrintCtx<'_>, scope: &ActScope, act_currency: Currency) -> Result<Party> {
    if let Some(contract) = scope.contract
        && let Some(item) = ctx.catalog_item_opt(&contract.id())?
        && let Some(account) = item.data.get_id("bankAccount")?
        && let Some(account) = ctx.catalog_item_opt(&account)?
        && module_sdk_ledger::fx::currency_of(ctx, &account)? == act_currency.as_str()
    {
        return ctx.organization_with_account(&scope.org, scope.to, &account);
    }
    ctx.organization_in(&scope.org, scope.to, act_currency.as_str())
}

/// The rows of our side of the act; a currency act (`in_currency`) has the amounts in the currency
/// before those in hryvnias.
fn act_rows(
    ctx: &PrintCtx<'_>,
    l: PrintLanguage,
    result: &ReportResult,
    in_currency: bool,
) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    for r in &result.rows {
        let total = r.style == RowStyle::Total;
        let label = document_text(r);
        let balance = total && label.starts_with("Сальдо");
        let date = match r.cells.get(DATE.key()) {
            Some(date) => report_cell("date", date),
            None => String::new(),
        };
        let mut document = if total {
            total_label(l, &label)
        } else {
            row_document(ctx, l, r)?
        };

        let (debit, credit) = row_amounts(l, r, balance, &DEBIT, &CREDIT);
        let mut amounts = Vec::new();
        if in_currency {
            let (cd, cc) = row_amounts(l, r, balance, &CUR_DEBIT, &CUR_CREDIT);
            // A movement in hryvnias only: the exchange difference of a currency debt (П(С)БО
            // 21 п. 7–8), which has no amount in the currency.
            let only_hryvnias = cd.is_empty() && cc.is_empty();
            if !total && only_hryvnias && !(debit.is_empty() && credit.is_empty()) {
                document.push_str(&format!(
                    " ({})",
                    lang::t(l, "курсова різниця", "exchange difference")
                ));
            }
            amounts.extend([cd, cc]);
        }
        amounts.extend([debit, credit]);

        let mut cells = vec![date, document];
        cells.extend(amounts);
        rows.push(json!({
            "cells": cells,
            "total": total,
        }));
    }
    Ok(rows)
}

/// The closing balance in hryvnias and, for a currency act, in its currency.
fn closing_balance(
    result: &ReportResult,
    currency: Option<Currency>,
) -> Result<(Amount, Option<CurAmount>)> {
    let totals = ActTotals::of(result, currency)?;
    let in_currency = match (currency, totals.cur) {
        (_, Some(t)) => Some(t.closing_balance),
        // An act in a currency that has no cells for it holds nothing in that currency.
        (Some(c), None) => Some(CurAmount::zero(c)),
        (None, None) => None,
    };
    Ok((totals.closing_balance, in_currency))
}

/// The period of the act. (Ukrainian, English).
fn period(from: NaiveDate, to: NaiveDate) -> (String, String) {
    let (from, to) = (format::date(from), format::date(to));
    (
        format!("за період з {from} по {to}"),
        format!("for the period from {from} to {to}"),
    )
}

/// Between whom and under what contract. (Ukrainian, English).
fn subject(org: &Party, cp: &Party, contract: &str, contract_en: &str) -> (String, String) {
    let mut uk = format!("між {} і {}", org.name, cp.name);
    if !contract.is_empty() {
        uk.push_str(&format!(" {}", under_contract(contract)));
    }
    let mut en = format!("between {} and {}", org.name_en, cp.name_en);
    if !contract_en.is_empty() {
        en.push_str(&format!(" under {contract_en}"));
    }
    (uk, en)
}

/// The words before the table. (Ukrainian, English).
fn preamble(org: &Party, cp: &Party, period: &str, period_en: &str) -> (String, String) {
    (
        format!(
            "Ми, що нижче підписалися, представники {}, з одного боку, і {}, з другого боку, \
             склали цей акт про те, що стан взаємних розрахунків {period} за даними обліку \
             такий:",
            org.name, cp.name
        ),
        format!(
            "We, the undersigned, the representatives of {}, on the one part, and {}, on the \
             other part, have drawn up this statement certifying that the state of mutual \
             settlements {period_en} according to the accounting records is as follows:",
            org.name_en, cp.name_en
        ),
    )
}

/// The conclusion of the counterparty with blanks to fill in. (Ukrainian, English).
fn blank_conclusion(cp: &Party, to: NaiveDate, currency: Option<Currency>) -> (String, String) {
    let date = format::date(to);
    let (unit, unit_en) = match &currency {
        Some(c) => (c.as_str(), c.as_str()),
        None => ("грн", module_sdk_ledger::info::UAH),
    };
    (
        format!(
            "За даними {} на {date} заборгованість на користь ______________________________ \
             становить ______________ {unit}.",
            cp.name
        ),
        format!(
            "According to the records of {} as of {date}, the balance due to \
             ______________________________ is ______________ {unit_en}.",
            cp.name_en
        ),
    )
}

/// The caption of our half of the table; its columns name their currencies in a currency act.
fn our_side(l: PrintLanguage, org: &Party, currency: Option<Currency>) -> String {
    let (unit, unit_en) = match currency {
        Some(_) => ("", ""),
        None => (", грн", ", UAH"),
    };
    lang::t(
        l,
        &format!("За даними {}{unit}", org.name),
        &format!("According to {}{unit_en}", org.name_en),
    )
}

/// The caption of the counterparty's half of the table, in the currency of the act.
fn their_side(l: PrintLanguage, cp: &Party, currency: Option<Currency>) -> String {
    let (unit, unit_en) = match &currency {
        Some(c) => (c.as_str(), c.as_str()),
        None => ("грн", module_sdk_ledger::info::UAH),
    };
    lang::t(
        l,
        &format!("За даними {}, {unit}", cp.name),
        &format!("According to {}, {unit_en}", cp.name_en),
    )
}

/// The headers of the two halves of the table: ours has also the hryvnia columns in a currency act.
fn headers(l: PrintLanguage, currency: Option<Currency>) -> (Vec<String>, Vec<String>) {
    let debit = lang::t(l, "Дебет", "Debit");
    let credit = lang::t(l, "Кредит", "Credit");
    let mut theirs = vec![
        lang::t(l, "Дата", "Date"),
        lang::t(l, "Документ", "Document"),
    ];
    let Some(c) = currency else {
        theirs.extend([debit, credit]);
        return (theirs.clone(), theirs);
    };

    theirs.extend([format!("{debit}, {c}"), format!("{credit}, {c}")]);
    let uah = lang::t(l, "грн", module_sdk_ledger::info::UAH);
    let mut ours = theirs.clone();
    ours.extend([format!("{debit}, {uah}"), format!("{credit}, {uah}")]);
    (ours, theirs)
}

/// The name of the file: the counterparty and the date of the act.
fn file_name(l: PrintLanguage, cp: &Party, to: NaiveDate) -> String {
    let date = format::date(to);
    match l {
        PrintLanguage::En => format!("{TITLE_EN} with {} as of {date}", cp.name_en),
        PrintLanguage::UkEn => format!("{TITLE} ({TITLE_EN}) з {} на {date}", cp.name),
        PrintLanguage::Uk => format!("{TITLE} з {} на {date}", cp.name),
    }
}
