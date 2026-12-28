//! «Звіт № 1-ОП» `excise.turnover_report`: the monthly report of a wholesaler of alcohol, tobacco
//! and liquids for electronic cigarettes (Закон № 3817-IX, ст. 72 ч. 3; the form and the Порядок —
//! наказ Мінфіну від 22.12.2025 № 641).
//!
//! A draft follows the books: every save fills the tables again and keeps what the accountant
//! entered. A posted report keeps its numbers, since the report filed is made of them: the next
//! month starts with them, and a later change of a document is shown as a difference. A report with
//! its date of filing is not changed or cancelled; a new or a clarifying one replaces it. The
//! document writes no entries.

pub mod model;
pub mod print;
mod warnings;

pub use model::TurnoverReport;

use module_sdk_ledger::app::{ItemRef, Menu};
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel::Period;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, DocDraft, DocInvariants, Kind, TypedRow};
use module_sdk_ledger::{BoundedReads, DocJudgement, InteractiveReads, PostingReads};

use crate::extensions::item::Kinds;
use crate::queries::turnover::{calculate, fill, tables_of, totals};
use crate::queries::{changes, filed};
use crate::rules::notices::ExciseNotice;
use model::{ReportHeader, ReportKind, ReportTables, ReportTotals};

/// The command of the form «Заповнити за даними обліку».
pub const FILL_COMMAND: &str = "excise.turnoverReport.fill";

/// Registers the document with its print form and its invariants.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(ReportDoc)
        .print(print::TurnoverReportForm)
        .typed::<TurnoverReport>()
        .invariants();
    m.menu(Menu::place(
        ItemRef::of::<TurnoverReport>(),
        Placement::new("reporting", "regulatory", 34).label("Звіти № 1-ОП (без файлу для ДПС)"),
    ));
}

/// The refusal to change a report already filed.
fn submitted() -> Error {
    Error::business(
        "Звіт уже подано до ДПС, тому його числа не змінюються. Щоб виправити їх, створіть «Звітний новий» до граничного строку або «Уточнений» після нього. Якщо дату подання введено помилково, спершу очистьте її",
    )
}

/// The stored document, if it is posted.
fn stored_posted(ctx: &dyn BoundedReads, doc: &Document) -> Result<Option<Document>> {
    Ok(ctx
        .document_opt(&doc.id)?
        .filter(|stored| stored.status == DocStatus::Posted))
}

/// Whether the report still has the month, the type and the tables of the stored one.
fn is_unchanged(stored: &Document, doc: &Document) -> Result<bool> {
    let f = ReportHeader::F;
    Ok(stored.org == doc.org
        && stored.header.read(f.month)? == doc.header.read(f.month)?
        && stored.header.read(f.report_kind)? == doc.header.read(f.report_kind)?
        && tables_of(stored)? == tables_of(doc)?)
}

/// The document type.
pub struct ReportDoc;

impl DocumentType for ReportDoc {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(TurnoverReport::CODE, "Звіт № 1-ОП", "Звіти № 1-ОП")
            .number_prefix("1ОП-")
            .command(
                DocumentCommand::new(FILL_COMMAND, "Заповнити за даними обліку").hint(
                    "Залишки й обіг — з документів місяця. Вибрані графи, виправлення й примітки лишаються",
                ),
            )
            .header_of::<ReportHeader>()
            .tables_of::<ReportTables>()
            .totals_of::<ReportTotals>()
    }

    /// The month that has just ended.
    fn new_draft(
        &self,
        _ctx: &dyn InteractiveReads,
        doc: &mut Document,
        _based_on: Option<&Document>,
    ) -> Result<()> {
        doc.header
            .write(ReportHeader::F.month, Period::of(doc.date).prev());
        Ok(())
    }

    fn fill_command(&self) -> Option<&'static str> {
        Some(FILL_COMMAND)
    }

    fn fill_check(&self, ctx: &dyn InteractiveReads, doc: &Document) -> Result<()> {
        match stored_posted(ctx, doc)? {
            Some(stored) if filed::is_submitted(&stored)? => Err(submitted()),
            Some(_) | None => Ok(()),
        }
    }

    fn fill(&self, _ctx: &dyn InteractiveReads, doc: &mut Document) -> Result<()> {
        let tables = tables_of(doc)?;
        totals(doc, &tables)
    }

    /// A draft follows the books. A posted report keeps its numbers until «Заповнити».
    fn fill_on_save(&self, ctx: &dyn PostingReads, doc: &mut Document) -> Result<()> {
        let Some(stored) = stored_posted(ctx, doc)? else {
            return fill(ctx, doc);
        };
        if filed::is_submitted(&stored)? && !is_unchanged(&stored, doc)? {
            return Err(submitted());
        }
        Ok(())
    }

    fn check(
        &self,
        ctx: &dyn BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit | Phase::Commit => out.notices(warnings::of(ctx, doc)?),
            Phase::Withdraw => {
                if let Some(stored) = stored_posted(ctx, doc)?
                    && filed::is_submitted(&stored)?
                {
                    return Err(submitted());
                }
                return Ok(());
            }
        };
        Ok(())
    }

    /// The last posted report of a month says when the books have changed since it was made.
    fn judges(&self) -> bool {
        true
    }

    fn judge(&self, ctx: &dyn PostingReads, doc: &Document) -> Result<DocJudgement> {
        let mut out = DocJudgement::default();
        let Some(month) = filed::month_of(doc)? else {
            return Ok(out);
        };
        let last = filed::of_month(ctx, &doc.org, month, None)?.pop();
        if last.is_none_or(|last| last.id != doc.id) {
            return Ok(out);
        }
        let changes = changes::since(ctx, doc)?;
        if !changes.is_empty() {
            let advice = if filed::is_submitted(doc)? {
                "Подайте уточнений звіт: до кінця наступного місяця — без штрафу"
            } else {
                "Натисніть «Заповнити за даними обліку» і проведіть звіт знову"
            };
            out.stale_calculation = Some(
                Notice::new(
                    ExciseNotice::BooksChanged,
                    format!(
                        "Документи змінено після складання звіту: {}. {advice}",
                        changes.join("; ")
                    ),
                )
                .at(ReportTables::F.turnover.name())
                .into_field_error(),
            );
        }
        Ok(out)
    }

    fn post(&self, _ctx: &PostingCtx<'_>, _doc: &Document) -> Result<MovementSet> {
        Ok(MovementSet::new())
    }
}

/// The report is ready: its month is over, the form was in force then, nothing is missing, and the
/// tables are those the books give.
impl DocInvariants for TurnoverReport {
    type Reading = DocDraft<TurnoverReport>;

    fn check_reads(
        draft: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        draft.strict_problems()?;
        let doc = &draft.doc;
        let Some(month) = filed::month_of(doc)? else {
            return Ok(());
        };
        month_is_reported(ctx, doc, month, errors)?;
        kind_fits(ctx, doc, month, errors)?;
        if !errors.is_empty() {
            return Ok(());
        }
        if let Some(stored) = stored_posted(ctx, doc)?
            && is_unchanged(&stored, doc)?
        {
            return Ok(());
        }

        let tables = tables_of(doc)?;
        if calculate(ctx, &doc.org, month, &tables)? != tables {
            errors.push(FieldError::new(
                ReportTables::F.turnover.name(),
                "Звіт не збігається з даними обліку. Натисніть «Заповнити за даними обліку»",
            ));
            return Ok(());
        }
        for (i, row) in tables.obstacles.iter().enumerate() {
            errors.push(FieldError::new(
                format!("{}[{i}]", ReportTables::F.obstacles.name()),
                row.obstacle.clone(),
            ));
        }
        Ok(())
    }
}

/// The month is over by the date of the report, and the form was in force in it.
fn month_is_reported(
    ctx: &dyn PostingReads,
    doc: &Document,
    month: Period,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let field = ReportHeader::F.month.name();
    if doc.date <= month.last_day() {
        errors.push(FieldError::new(
            field,
            format!(
                "Звіт складають, коли місяць закінчився: дата звіту має бути після {}",
                module_sdk_ledger::kernel::format_date_ua(month.last_day())
            ),
        ));
    }
    if Kinds::on(ctx, month.last_day())?.is_empty() {
        errors.push(FieldError::new(
            field,
            "За цей місяць звіт подавали за попередньою формою, якої програма не складає. Нова форма діє для звітів за лютий 2026 року й пізніші",
        ));
    }
    Ok(())
}

/// One «Звітний» a month; the other types correct an earlier report.
fn kind_fits(
    ctx: &dyn PostingReads,
    doc: &Document,
    month: Period,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = ReportHeader::F;
    let Some(kind) = doc.header.read(f.report_kind)? else {
        return Ok(());
    };

    let others = filed::of_month(ctx, &doc.org, month, Some(AnyDocRef(doc.id)))?;
    let month = month.label_ua();
    let wrong = match (kind, others.is_empty()) {
        (ReportKind::Reporting, false) => Some(format!(
            "Звіт за {month} уже є. Щоб виправити його, виберіть тип «Звітний новий» або «Уточнений»"
        )),
        (ReportKind::NewReporting | ReportKind::Clarifying, true) => Some(format!(
            "За {month} ще немає проведеного звіту, який можна виправити. Виберіть тип «Звітний»"
        )),
        (ReportKind::Reporting, true)
        | (ReportKind::NewReporting | ReportKind::Clarifying, false) => None,
    };
    if let Some(text) = wrong {
        errors.push(FieldError::new(f.report_kind.name(), text));
    }

    numbers(doc, kind, errors)
}

/// The numbers a clarifying report names: its own and that of the report it clarifies.
fn numbers(doc: &Document, kind: ReportKind, errors: &mut Vec<FieldError>) -> Result<()> {
    if kind != ReportKind::Clarifying {
        return Ok(());
    }

    let f = ReportHeader::F;
    if doc.header.read(f.clarifying_number)?.is_none_or(|n| n < 1) {
        errors.push(FieldError::new(
            f.clarifying_number.name(),
            "Вкажіть порядковий номер уточненого звіту, починаючи з 1",
        ));
    }

    let corrected = doc.header.read(f.corrected_number)?;
    if corrected.is_none_or(|n| n.trim().is_empty()) {
        errors.push(FieldError::new(
            f.corrected_number.name(),
            "Вкажіть реєстраційний номер звіту, який уточнюєте, — він у квитанції",
        ));
    }
    Ok(())
}
