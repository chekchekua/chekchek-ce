//! «Протокол інвентаризаційної комісії» (`closing.count_protocol`): the results of the counts, the
//! conclusions of the commission on the causes of the shortages and the surpluses and its proposals
//! (Положення про інвентаризацію № 879, розд. IV п. 1). The head approves the protocol within five
//! working days after the counts are finished (розд. IV п. 2).
//!
//! The protocol posts no entries: the documents entered by the counts reflect their results in the
//! period in which the counts are finished (розд. IV п. 3).

pub mod print {
    pub mod count_protocol_form;
}

use std::collections::BTreeSet;

use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel::dates::next_day;
use module_sdk_ledger::kernel::format_date_ua;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, Kind, TypedRow,
};

use super::common::{form_header, form_rows};
use super::count_common::CountOrder;
use crate::model::norms::{ANNUAL_COUNT_MONTHS, COUNT_PROTOCOL_APPROVAL_DAYS};
use crate::queries::annual_count;
use crate::rules::notices::ClosingDocNotice;

module_sdk_ledger::document_kind!(
    /// «Протокол інвентаризаційної комісії».
    pub CountProtocol = "closing.count_protocol"
);
module_sdk_ledger::typed_document!(
    CountProtocol => header = ProtocolHeader, tables = ProtocolTables, totals = ProtocolTotals
);

/// Code of the document type.
pub const COUNT_PROTOCOL: &str = CountProtocol::CODE;
/// The command «Заповнити інвентаризаціями» of the form.
pub const FILL_PROTOCOL: &str = "closing.countProtocol.fill";

/// The header: the order, the end of the counts, the approval and the conclusion.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ProtocolHeader {
    #[field(flatten)]
    pub order: CountOrder,
    #[field(
        label = "Дата завершення інвентаризації",
        hint = "Порожньо — дата протоколу. Результати відображають в обліку періоду, у якому інвентаризацію завершено (Положення № 879, розд. IV п. 3)"
    )]
    pub count_completed_on: Option<Date>,
    #[field(
        label = "Дата затвердження керівником",
        hint = "Протягом 5 робочих днів після завершення інвентаризації (Положення № 879, розд. IV п. 2)"
    )]
    pub approved_on: Option<Date>,
    #[field(
        label = "Висновок комісії",
        hint = "Загальний висновок і пропозиції, що не стосуються окремої інвентаризації"
    )]
    pub commission_conclusion: Option<String>,
}

/// A row: a count, what it found, the cause and the proposal of the commission.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ProtocolRow {
    #[field(
        label = "Акт (опис) інвентаризації",
        hint = "Назва, номер і дата; «Заповнити інвентаризаціями» вписує документи з програми"
    )]
    pub count_act: String,
    #[field(label = "Нестача, грн")]
    pub shortage_amount: Option<Amount>,
    #[field(label = "Лишок, грн")]
    pub surplus_amount: Option<Amount>,
    #[field(
        label = "Інші результати",
        hint = "Неузгоджена чи безнадійна заборгованість, непридатні запаси"
    )]
    pub findings: Option<String>,
    #[field(label = "Причини", hint = "Чому виникла нестача чи лишок")]
    pub difference_cause: Option<String>,
    #[field(
        label = "Пропозиція комісії",
        hint = "Оприбуткувати, списати в межах норм, стягнути з винної особи, залік пересортиці"
    )]
    pub proposal: Option<String>,
}

/// The table parts of the protocol: the counts and the commission.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct ProtocolTables {
    #[table(label = "Результати інвентаризації")]
    pub count_results: Vec<ProtocolRow>,
    #[table(label = module_sdk_ledger::people::COMMISSION_LABEL)]
    pub commission: Vec<module_sdk_ledger::people::CommissionMember>,
}

/// The totals of the rows, in hryvnias.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct ProtocolTotals {
    #[field(label = "Нестача, грн")]
    pub shortage_amount: Option<Amount>,
    #[field(label = "Лишок, грн")]
    pub surplus_amount: Option<Amount>,
}

/// The day the counts were finished: the one entered, otherwise the date of the protocol.
pub(crate) fn completed_on(doc: &Document, entered: Option<Date>) -> Date {
    match entered {
        Some(date) => date,
        None => doc.date,
    }
}

/// The last day to approve the protocol: the fifth working day after `completed`; `None` before the
/// norm is in force.
fn approval_due(ctx: &dyn BoundedReads, completed: Date) -> Result<Option<Date>> {
    let Some((days, _)) = COUNT_PROTOCOL_APPROVAL_DAYS.version(ctx, completed)? else {
        return Ok(None);
    };
    let calendar = NormCalendar::load(ctx)?;
    let mut due = completed;
    for _ in 0..days {
        due = calendar.next_working_day(next_day(due));
    }
    Ok(Some(due))
}

impl DocumentType for CountProtocol {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            COUNT_PROTOCOL,
            "Протокол інвентаризаційної комісії",
            "Протоколи інвентаризаційної комісії",
        )
        .number_prefix("ПІ-")
        .command(DocumentCommand::new(FILL_PROTOCOL, "Заповнити інвентаризаціями").hint(
            "Додає інвентаризації за три місяці до дати завершення — запаси, необоротні активи, касу, кошти в банку, розрахунки — з їхніми нестачами й лишками",
        ))
        .totals_of::<ProtocolTotals>()
        .header_of::<ProtocolHeader>()
        .tables_of::<ProtocolTables>()
    }

    /// The totals of the rows.
    fn fill(&self, _ctx: &dyn InteractiveReads, doc: &mut Document) -> Result<()> {
        let rows = form_rows(doc, ProtocolTables::F.count_results);
        let shortage: Amount = rows.iter().filter_map(|r| r.shortage_amount).sum();
        let surplus: Amount = rows.iter().filter_map(|r| r.surplus_amount).sum();
        let t = ProtocolTotals::F;
        doc.totals.write(t.shortage_amount, shortage);
        doc.totals.write(t.surplus_amount, surplus);
        Ok(())
    }

    /// The approval later than the fifth working day ([`Phase::Edit`]).
    fn check(
        &self,
        ctx: &dyn BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        let h = form_header::<ProtocolHeader>(doc);
        let Some(approved) = h.approved_on else {
            return Ok(());
        };
        let completed = completed_on(doc, h.count_completed_on);
        if let Some(due) = approval_due(ctx, completed)?.filter(|due| approved > *due) {
            out.notice(
                Notice::new(
                    ClosingDocNotice::CountProtocolApprovedLate,
                    format!(
                        "Протокол затверджено {}, а строк — до {}: 5 робочих днів після завершення інвентаризації {} (Положення № 879, розд. IV п. 2)",
                        format_date_ua(approved),
                        format_date_ua(due),
                        format_date_ua(completed)
                    ),
                )
                .at(ProtocolHeader::F.approved_on.name()),
            );
        }
        Ok(())
    }

    fn post(&self, _ctx: &PostingCtx<'_>, _doc: &Document) -> Result<MovementSet> {
        // The documents entered by the counts reflect their results.
        Ok(MovementSet::new())
    }
}

impl DocInvariants for CountProtocol {
    type Reading = DocDraft<CountProtocol>;

    fn check_reads(
        doc: &Self::Reading,
        _ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        module_sdk_ledger::people::check_commission(
            ProtocolTables::F.commission,
            &doc.tables.commission,
            // The protocol is of the whole commission, not of one person's assets.
            None,
            errors,
        );
        let table = ProtocolTables::F.count_results;
        if doc.tables.count_results.is_empty() {
            errors.push(FieldError::new(
                table.name(),
                "Додайте хоча б одну інвентаризацію",
            ));
        }
        for (i, row) in doc.tables.count_results.iter().enumerate() {
            for (field, amount) in [
                (ProtocolRow::F.shortage_amount, row.shortage_amount),
                (ProtocolRow::F.surplus_amount, row.surplus_amount),
            ] {
                if amount.is_some_and(|a| a.is_negative()) {
                    errors.push(table.row_error(i, field, "сума не може бути від'ємною"));
                }
            }
        }
        let completed = completed_on(&doc.doc, doc.header.count_completed_on);
        if doc.header.approved_on.is_some_and(|d| d < completed) {
            errors.push(FieldError::new(
                ProtocolHeader::F.approved_on.name(),
                format!(
                    "Протокол затверджують після завершення інвентаризації {}",
                    format_date_ua(completed)
                ),
            ));
        }
        Ok(())
    }
}

/// «Заповнити інвентаризаціями»: adds the counts of every module dated within the months of the
/// norm up to the end of the counts, by date. A count the protocol names already stays as it is.
pub(crate) fn fill_counts(ctx: &ReadCtx<'_>, doc: &mut Document) -> Result<()> {
    let header = form_header::<ProtocolHeader>(doc);
    let to = completed_on(doc, header.count_completed_on);
    let Some((months, _)) = ANNUAL_COUNT_MONTHS.version(ctx, to)? else {
        return Err(Error::field(
            ProtocolHeader::F.count_completed_on.name(),
            "Положення № 879 діє з 01.01.2015: впишіть інвентаризації вручну",
        ));
    };
    let from = annual_count::window_start(to, months)?;
    let table = ProtocolTables::F.count_results;
    let named: BTreeSet<String> = form_rows(doc, table)
        .into_iter()
        .filter_map(|r| r.count_act)
        .collect();

    let f = ProtocolRow::F;
    let mut rows = Vec::new();
    for count in annual_count::counts(ctx, &doc.org, from, to)? {
        let Some(title) = ctx.document_title(&count.document)? else {
            continue;
        };
        if named.contains(&title) {
            continue;
        }
        let mut row = Row::new();
        row.write(f.count_act, title);
        row.write_opt(f.shortage_amount, count.shortage);
        row.write_opt(f.surplus_amount, count.surplus);
        row.write_opt(f.findings, count.findings);
        rows.push(row);
    }
    doc.tables
        .entry(table.name().to_string())
        .or_default()
        .extend(rows);
    Ok(())
}

/// Registers the document type with its invariants and its print form.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(CountProtocol)
        .print(print::count_protocol_form::CountProtocolForm)
        .typed::<CountProtocol>()
        .invariants();
}
