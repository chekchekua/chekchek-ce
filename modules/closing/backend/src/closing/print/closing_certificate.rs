//! «Довідка-розрахунок закриття місяця», the default print form of the document `month_closing`:
//! the accounting note (бухгалтерська довідка) on whose basis the closing entries of a month are
//! recorded.
//!
//! Mandatory details of a primary document (Art. 9 of Law 996-XIV): the title, number and date, the
//! organization, the content of the operation (the reporting period, the kind of the closing, every
//! closing step with its state, the number of entries and movements and their amount, the results
//! of the checks and calculations of the steps), the entries by step with the total and the total
//! in words, the positions and names of the persons who drew it up and checked it.

use std::collections::BTreeMap;

use module_sdk_ledger::closing::applicability;
use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Col, Frame, Signature, Table},
};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::{FieldSet, TypedRow};
use module_sdk_ledger::{Names, StoredGlEntry};
use serde::Serialize;

use module_sdk_ledger::closing::document::MONTH_CLOSING;
use module_sdk_ledger::closing::{
    ClosingKind, MonthClosingHeader, MonthClosingTables, StepResult, StepStatus, journal,
};

/// Code of the form.
pub const CLOSING_CERTIFICATE: &str = "closing.certificate";

const TEMPLATE: &str = include_str!("../../../templates/closing_certificate.typ");

/// Title of the form.
const TITLE: &str = "Довідка-розрахунок закриття місяця";

/// «Довідка-розрахунок закриття місяця».
pub struct ClosingCertificate;

fn status_label(status: Option<StepStatus>) -> &'static str {
    match status {
        Some(StepStatus::Done) => "Виконано",
        Some(StepStatus::Skipped) => "Без зауважень",
        Some(StepStatus::Error) => "Помилка",
        Some(StepStatus::Pending) | None => "Не виконано",
    }
}

fn kind_label(kind: Option<ClosingKind>) -> &'static str {
    match kind {
        Some(ClosingKind::Quarter) => "квартальне (з розрахунком податку на прибуток)",
        Some(ClosingKind::Year) => "річне (зі списанням сальдо рахунку 79 на рахунок 44)",
        Some(ClosingKind::Month) | None => "місячне",
    }
}

/// The entries of a step under its title.
#[derive(Serialize)]
pub struct EntriesGroup {
    title: String,
    table: Table,
}

/// A diagnostic of a step.
#[derive(Serialize)]
pub struct ResultItem {
    severity: &'static str,
    text: String,
}

/// The diagnostics of a step.
#[derive(Serialize)]
pub struct StepResults {
    step: String,
    items: Vec<ResultItem>,
}

/// The data of the form (the keys of `closing_certificate.typ`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CertificateData {
    frame: Frame,
    title: &'static str,
    number: String,
    date: String,
    subtitle: String,
    org: Party,
    /// The period, the kind of the closing and the lock date: label and value.
    info: [[String; 2]; 3],
    steps: Table,
    not_applicable: Option<String>,
    results: Vec<StepResults>,
    groups: Vec<EntriesGroup>,
    posted: bool,
    total: String,
    words: Option<String>,
    signatures: [Option<Signature>; 2],
}

fn severity_label(s: Severity) -> &'static str {
    match s {
        Severity::Info => "",
        Severity::Warning => "Попередження",
        Severity::Error => "Помилка",
    }
}

/// `361: ТОВ «Альфа»; Договір № П-1` — an account with the names of its subconto values.
fn side(names: &Names<'_>, account: &str, subs: &[Option<String>; 3]) -> String {
    let subs: Vec<String> = subs.iter().flatten().map(|v| names.get(v)).collect();
    if subs.is_empty() {
        account.to_string()
    } else {
        format!("{account}: {}", subs.join("; "))
    }
}

/// The entries of one step as a table with the total row.
fn step_entries_table(names: &Names<'_>, entries: &[&StoredGlEntry]) -> (Table, Amount) {
    let mut t = Table::new(vec![
        Col::center("№"),
        Col::text("Дебет", 3),
        Col::text("Кредит", 3),
        Col::number("Сума, грн"),
        Col::text("Зміст операції", 4),
    ])
    .size(75);
    let mut total = Amount::ZERO;
    for (i, e) in entries.iter().enumerate() {
        total += e.entry.amount;
        t.row(vec![
            (i + 1).to_string(),
            side(names, &e.entry.dr, &e.entry.dr_sub),
            side(names, &e.entry.cr, &e.entry.cr_sub),
            format::amount(e.entry.amount),
            e.entry.content.clone(),
        ]);
    }
    t.bold_row(vec![
        String::new(),
        "Разом".to_string(),
        String::new(),
        format::amount(total),
        String::new(),
    ]);
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    (t, total)
}

/// The amount of the entries of a step. Reversals (сторно) are shown apart: a step whose reversal is
/// as large as its entry (the trade markup: Дт 285 Кт 282 and the reversal of Дт 902 Кт 282) nets to
/// zero, although it did record entries.
fn step_amount(entries: &[&StoredGlEntry]) -> String {
    let sum = |reversals: bool| -> Amount {
        entries
            .iter()
            .map(|e| e.entry.amount)
            .filter(|a| a.is_negative() == reversals)
            .sum()
    };
    let (recorded, reversed) = (sum(false), sum(true));
    if reversed.is_zero() {
        return format::amount_or_blank(recorded);
    }
    let reversed = format!("сторно {}", format::amount(reversed));
    if recorded.is_zero() {
        reversed
    } else {
        format!("{}\n{reversed}", format::amount(recorded))
    }
}

/// The diagnostics of the steps of the recorded closing of this document (the closing table keeps
/// them; the document keeps only the counts).
fn recorded_steps(ctx: &PrintCtx<'_>, doc: &Document, period: Period) -> Result<Vec<StepResult>> {
    Ok(journal(ctx, &doc.org, period, period)?
        .into_iter()
        .find(|j| j.doc_id == Some(doc.id))
        .map(|j| j.steps)
        // saturate: a closing without a journal of its steps prints no counts
        .unwrap_or_default())
}

/// The steps of the closing with their entries and diagnostics, as the form lists them.
struct Listing<'a> {
    names: Names<'a>,
    by_source: BTreeMap<&'a str, Vec<&'a StoredGlEntry>>,
    recorded: Vec<StepResult>,
    /// The codes of the steps already seen, listed or not.
    seen: Vec<String>,
    /// The number of the last step listed.
    number: usize,
    steps: Table,
    groups: Vec<EntriesGroup>,
    results: Vec<StepResults>,
    total: Amount,
}

/// A step of the document as the listing prints it.
struct Step {
    code: String,
    label: String,
    status: Option<StepStatus>,
    movements: i64,
}

impl<'a> Listing<'a> {
    fn new(
        ctx: &'a PrintCtx<'_>,
        doc: &Document,
        period: Period,
        entries: &'a [StoredGlEntry],
    ) -> Result<Self> {
        let mut by_source: BTreeMap<&str, Vec<&StoredGlEntry>> = BTreeMap::new();
        for e in entries {
            by_source.entry(e.source.as_str()).or_default().push(e);
        }
        let mut recorded = recorded_steps(ctx, doc, period)?;
        // Steps that do not apply to the organization and did nothing are not listed, as on the
        // closing screen (one rule, `module_sdk_ledger::closing::applicability`).
        applicability::mark(ctx, &doc.org, period, &mut recorded)?;
        Ok(Listing {
            names: ctx.names(),
            by_source,
            recorded,
            seen: Vec::new(),
            number: 0,
            steps: Table::new(vec![
                Col::center("№"),
                Col::text("Крок закриття", 3),
                Col::center("Стан"),
                Col::number("Проводок і рухів"),
                Col::number("Сума проводок, грн"),
            ]),
            groups: Vec::new(),
            results: Vec::new(),
            total: Amount::ZERO,
        })
    }

    /// A step of the document; one that does not apply and has no entries is left out.
    fn step(&mut self, step: Step) {
        let Step {
            code,
            label,
            status,
            movements,
        } = step;
        let entries = match self.by_source.get(code.as_str()) {
            Some(entries) => entries.clone(),
            None => Vec::new(),
        };
        self.seen.push(code.clone());
        let recorded = self.recorded.iter().find(|s| s.code == code);
        if entries.is_empty() && recorded.is_some_and(|s| s.not_applicable.is_some()) {
            return;
        }

        self.number += 1;
        let title = format!("{}. {label}", self.number);
        let items: Vec<ResultItem> = recorded
            .into_iter()
            .flat_map(|s| &s.diagnostics)
            .map(|d| ResultItem {
                severity: severity_label(d.severity()),
                text: d.message.clone(),
            })
            .collect();
        if !items.is_empty() {
            self.results.push(StepResults {
                step: title.clone(),
                items,
            });
        }
        self.steps.row(vec![
            self.number.to_string(),
            label,
            status_label(status).to_string(),
            format::int(movements),
            step_amount(&entries),
        ]);
        if !entries.is_empty() {
            self.group(title, &entries);
        }
    }

    fn group(&mut self, title: String, entries: &[&StoredGlEntry]) {
        let (table, sum) = step_entries_table(&self.names, entries);
        self.total += sum;
        self.groups.push(EntriesGroup { title, table });
    }

    /// The entries of sources that are not in the steps table (a step registered later), and the
    /// total row.
    fn finish(&mut self) {
        for (source, entries) in std::mem::take(&mut self.by_source) {
            if !self.seen.iter().any(|c| c == source) {
                self.group(format!("Інші проводки закриття ({source})"), &entries);
            }
        }
        self.steps.bold_row(vec![
            String::new(),
            "Разом".to_string(),
            String::new(),
            String::new(),
            format::amount(self.total),
        ]);
        self.steps.fit_width(data::PORTRAIT_WIDTH_MM);
    }
}

/// Form data.
pub fn certificate_data(ctx: &PrintCtx<'_>, doc: &Document) -> Result<CertificateData> {
    let org = ctx.organization(&doc.org, doc.date)?;
    let h = MonthClosingHeader::read_draft(&doc.header).strict()?;
    // The system document is saved with its period only (`module_sdk_ledger::closing::document`,
    // validate).
    let period = doc.header.read_req(MonthClosingHeader::F.period)?;
    let posted = doc.status == DocStatus::Posted;
    let entries = if posted {
        ctx.recorder_entries(&doc.id)?
    } else {
        Vec::new()
    };
    let mut listing = Listing::new(ctx, doc, period, &entries)?;
    for row in doc.table_draft(MonthClosingTables::F.steps).strict()? {
        listing.step(Step {
            // saturate: a step row without a code prints an empty cell
            code: row.code.unwrap_or_default(),
            // saturate: a step row without a label prints an empty cell
            label: row.label.unwrap_or_default(),
            status: row.status,
            // saturate: a step without its count of movements prints 0
            movements: row.movements.unwrap_or(0),
        });
    }
    listing.finish();
    let total = listing.total;

    let lock_text = if h.lock == Some(true) {
        format!("встановлено по {}", format::date(period.last_day()))
    } else {
        "не встановлювалась".to_string()
    };
    Ok(CertificateData {
        frame: Frame::document(ctx, doc, TITLE),
        title: TITLE,
        number: doc.number.clone(),
        date: format::date_long(doc.date),
        subtitle: format!("за {}", format::period(period)),
        info: [
            ["Звітний період".to_string(), format::period(period)],
            ["Вид закриття".to_string(), kind_label(h.kind).to_string()],
            ["Дата заборони змін".to_string(), lock_text],
        ],
        steps: listing.steps,
        not_applicable: applicability::summary(&listing.recorded),
        results: listing.results,
        groups: listing.groups,
        posted,
        total: format::amount(total),
        words: (!total.is_zero()).then(|| words::words_uah(total)),
        signatures: [
            Some(Signature::new("Склав", "Бухгалтер", &SignatoryName::BLANK)),
            Signature::accountant("Перевірив", &org),
        ],
        org,
    })
}

impl PrintForm for ClosingCertificate {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(CLOSING_CERTIFICATE, TITLE)
            .document(MONTH_CLOSING)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "довідка-розрахунок друкується з документа «Закриття місяця»",
            ));
        };
        data::source(
            TEMPLATE,
            &certificate_data(ctx, doc)?,
            data::document_file_name(TITLE, doc),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(status_label(Some(StepStatus::Done)), "Виконано");
        assert_eq!(status_label(Some(StepStatus::Skipped)), "Без зауважень");
        assert_eq!(status_label(Some(StepStatus::Error)), "Помилка");
        assert_eq!(status_label(Some(StepStatus::Pending)), "Не виконано");
        assert_eq!(kind_label(Some(ClosingKind::Month)), "місячне");
        assert_eq!(severity_label(Severity::Warning), "Попередження");
    }
}
