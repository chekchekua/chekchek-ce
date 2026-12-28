//! «Декларація платника єдиного податку — ФОП» (ДЄ-) and «Декларація платника єдиного податку
//! третьої групи (юридичної особи)» (ДЮ-), наказ Мінфіну від 19.06.2015 № 578 у ред. наказу від
//! 31.01.2025 № 57.
//!
//! Posting writes no entries: a posted declaration marked filed is a snapshot of the filed rows.
//! Whether it is filed, with the date and the receipt, is not a field of the document: the journal
//! of submissions keeps it (`module_sdk_ledger::xml::filing`; the mark is set by
//! `regforms.filing.set {document}`, and the document shows it as `extra.filing`). The next period
//! takes rows 13 and 24 (J0103509: 09 and 20) from it, and a clarifying declaration compares with
//! it (rows 15–20, 26–29; J0103509: 13–18, 22–25). A filed declaration cannot be changed or
//! unposted: corrections are made by a new «уточнююча» / «звітна нова» document (п. 50.1 ПКУ).

pub mod print {
    pub mod fop_declaration_form;
}
mod fill;
mod meta;
pub mod model;

pub use fill::{fill_document, period_of, rows_of};
pub use meta::DOC_TYPES;
pub use model::{
    DeclDocType, DeclForm, DeclarationHeader, DeclarationTables, DeclarationTotals, FopDeclaration,
    LegalDeclaration,
};

use std::sync::Arc;

use module_sdk_ledger::app::{ItemRef, Menu};
use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::field_states::FieldState;
use module_sdk_ledger::kernel::{Year, format_amount_ua};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_profile::status_doc;
use module_sdk_ledger::xml::DocState;
use module_sdk_ledger::xml::ReportPeriod;
use module_sdk_ledger::xml::filing;

use crate::rules::notices::FopNotice;
use module_sdk_ledger::typed::{
    DocDraft, DocInvariants, FieldId, FieldSet, FieldValue, Kind, TypedRow,
};

use crate::domain::calendar::year_field;
use crate::domain::decl_period::DeclPeriod;
use crate::domain::declaration::{DeclRows, Meaning};
use crate::model::status::{Group, Timeline, org_kind};
use crate::queries::declaration;
use crate::queries::opening;

pub struct DeclarationDoc {
    pub legal: bool,
}

impl DeclarationDoc {
    pub fn code(&self) -> &'static str {
        if self.legal {
            LegalDeclaration::CODE
        } else {
            FopDeclaration::CODE
        }
    }
}

/// The stored rows of a table part; empty if there are none.
fn table_rows<'a>(doc: &'a Document, table: &str) -> &'a [Row] {
    // saturate: a draft without the table has no rows
    doc.tables.get(table).map_or(&[], Vec::as_slice)
}

/// Whether a declaration is filed with the ДПС: posted and marked in the journal of submissions
/// (`module_sdk_ledger::xml::filing`, the only home of the fact «подано»).
pub fn is_filed(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    Ok(doc.is_posted() && filing::document_filed(ctx, doc)?)
}

/// The declaration as a report (`module_sdk_ledger::xml::filing::FiledDocuments`): its form, its
/// cumulative period and its state («звітна» 1, «звітна нова» 2, «уточнююча» 3; наказ № 729). A
/// draft without a form or period, and a «довідково» declaration, is not a report.
pub fn report_of(doc: &Document) -> Result<Option<module_sdk_ledger::xml::filing::DocFiling>> {
    let h = DeclarationHeader::F;
    let (Some((year, period)), Some(form), Some(kind)) = (
        period_of(doc)?,
        stored_field(doc, h.form)?,
        stored_field(doc, h.doc_type)?,
    ) else {
        return Ok(None);
    };
    let state = match kind {
        DeclDocType::Report => DocState::Original,
        DeclDocType::ReportNew => DocState::New,
        DeclDocType::Clarifying => DocState::Clarifying,
        DeclDocType::Reference => return Ok(None),
    };
    let year = year_field(year, h.year.name(), "Некоректний рік")?;
    Ok(period.tax_period(year).map(|p| filing::DocFiling {
        form: form.code().to_string(),
        period: ReportPeriod::from(p),
        state,
    }))
}

/// A header field of a stored declaration; `None` if blank. A value that cannot be read is an error
/// naming the document and the value: it is a code the type does not know, which saving rejects
/// (`doc.save`, error 1001), so only a damaged database or one of another format holds it. Read as
/// blank, it would silently turn a filed declaration into «не подано» (unposted, edited, left out
/// of the next period and of the clarifying one) or move it out of its period.
pub fn stored_field<T: FieldValue>(
    doc: &Document,
    field: FieldId<T, impl Sized>,
) -> Result<Option<T>> {
    doc.header.read(field).map_err(|e| {
        Error::business(format!(
            "Декларація {} від {}: {e}. Значення в базі пошкоджене: перевірте базу або відновіть її з резервної копії",
            doc.number,
            module_sdk_ledger::kernel::format_date_ua(doc.date)
        ))
    })
}

pub const FILL_COMMAND: &str = "fop.declaration.fill";
/// Why the state and the rows of a filed declaration are read-only (`fieldStates.<field>.hint`):
/// an error of a filed declaration is corrected by a new one (п. 50.1 ПКУ).
const FILED_HINT: &str =
    "Декларацію подано до ДПС: змінюється уточнюючою або звітною новою декларацією (п. 50.1 ПКУ)";

impl DocumentType for DeclarationDoc {
    fn meta(&self) -> DocumentTypeMeta {
        meta::meta(self.legal)
    }

    fn fill_command(&self) -> Option<&'static str> {
        Some(FILL_COMMAND)
    }

    fn fill_check(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &Document,
    ) -> Result<()> {
        fill::fill_check(ctx, doc)
    }

    fn new_draft(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        _based_on: Option<&Document>,
    ) -> Result<()> {
        // Takes the last reporting period finished by the date of the draft. The client dates a new
        // document with the working period (as for payroll documents), not with the server's today.
        // A working month that ends a quarter counts as that quarter.
        let on = if doc.date == Date::default() {
            ctx.today()
        } else {
            doc.date
        };
        let p = Period::of(on);
        let prev_q_end = if p.is_quarter_end() && on == p.last_day() {
            p
        } else {
            p.quarter_start().prev()
        };
        let year = prev_q_end.year_of();
        let quarterly = DeclPeriod::of_month(prev_q_end.month())
            // saturate: the end of a quarter is a month of a period: the fallback to the year is unreachable
            .unwrap_or(DeclPeriod::Year);
        let p = match annual_group(ctx, &doc.org, year)? {
            Some(_) => DeclPeriod::Year,
            None => quarterly,
        };
        let h = DeclarationHeader::F;
        doc.header.write(h.year, i64::from(prev_q_end.year()));
        doc.header.write(h.period_type, p);
        Ok(())
    }

    /// A declaration that is not filed yet always shows the current data; a filed one keeps
    /// the rows it was filed with.
    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let h = DeclarationHeader::F;
        let rows = DeclarationTables::F.rows.name();
        let stored = filed_unchanged(ctx, doc)?;
        if stored.is_none() {
            match fill_document(ctx, doc) {
                Ok(_) => {
                    doc.header.unset(h.fill_problem);
                }
                Err(Error::Business(m)) => {
                    doc.tables.insert(rows.to_string(), Vec::new());
                    doc.header.write(h.fill_problem, m);
                }
                Err(Error::Validation { .. }) => {}
                Err(e) => return Err(e),
            }
        }
        // saturate: a blank field of a draft counts as zero, as in the form and in the
        // recalculation
        let total = doc.header.read(h.payable)?.unwrap_or_default();
        doc.totals.write(DeclarationTotals::F.total, total);
        Ok(())
    }

    fn fill_on_save(&self, ctx: &dyn PostingReads, doc: &mut Document) -> Result<()> {
        changed_to_not_annual(ctx, doc)
    }

    /// A declaration posted as filed with the ДПС keeps the rows and the state it was filed with:
    /// `fill` refuses to change them (п. 50.1 ПКУ: an error is corrected by a new declaration,
    /// [`FILED_HINT`]).
    fn view(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        out: &mut DocView,
    ) -> Result<()> {
        let filed = match ctx.document_opt(&doc.id)? {
            Some(d) => is_filed(ctx, &d)?,
            None => false,
        };
        if filed {
            out.state(
                DeclarationTables::F.rows.name(),
                FieldState::read_only().with_hint(FILED_HINT),
            );
        }
        Ok(())
    }

    /// [`Phase::Commit`] checks the declaration's state against its date (`correction_on_its_day`:
    /// «звітна нова» before the deadline, «уточнююча» after it), from the document itself.
    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Commit => {
                correction_on_its_day(doc, out)?;
                annual_period(ctx, doc, out)
            }
            // A declaration filed with the ДПС is not unposted (п. 50.1 ПКУ; its «подано» mark is
            // the filing record of `module_sdk_ledger::xml::filing`, read by the document's key).
            // The form sees this rejection, so it does not offer «Скасувати проведення».
            Phase::Withdraw if is_filed(ctx, doc)? => Err(Error::business(format!(
                "Декларацію {} позначено поданою до ДПС: скасувати її проведення не можна. Для виправлення складіть «звітну нову» (до граничного строку) або уточнюючу декларацію (п. 50.1 ПКУ); якщо декларацію насправді не подано — спершу зніміть позначку «подано»",
                doc.number
            ))),
            Phase::Edit | Phase::Withdraw => Ok(()),
        }
    }

    /// Posting warnings that compare the declaration with the books (the opening data, the filed
    /// declaration of the previous period, a fresh fill, the current data of a filed one). They
    /// read the history and other documents, so they are warnings of posting, not of the form.
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Commit if out.shows_warnings() => {}
            Phase::Commit | Phase::Edit | Phase::Withdraw => return Ok(()),
        }
        let h = DeclarationHeader::read_draft(&doc.header);
        let t = DeclarationTables::F;
        let rows = t.rows.name();
        let year = doc.header.read(DeclarationHeader::F.year)?;
        // A year out of the calendar is the error of the invariants, no warnings for it.
        let (Some(Ok(year)), Some(p)) = (
            year.map(|y| year_field(y, DeclarationHeader::F.year.name(), "")),
            h.value.period_type,
        ) else {
            return Ok(());
        };
        let h = h.value;
        if let Some(n) = opening::missing_warning(ctx, &doc.org, year)? {
            out.notice(n.at(rows));
        }
        // The advances of groups 1–2 are in the annual declaration only.
        if p == DeclPeriod::Year
            && let Some(gap) = opening::RateGap::of_year(ctx, &doc.org, year)?
        {
            out.notice(gap.notice().at(rows));
        }
        // Warns when 3 % without VAT stays in force beyond the window of its cancellation within
        // the declaration period: its income is taxed at 3 % only if the register keeps that rate
        // (пп. 5 п. 293.8 ПКУ).
        if let Some(o) = status_doc::overdue_rate3(ctx, &doc.org, year.first_day(), p.end(year))? {
            out.notice(o.notice(ctx)?.at(rows));
        }
        // Annex 1 of the annual declaration with the months before the start taken by default.
        if !crate::documents::stored_rows(doc, t.esv_annex).is_empty()
            && let Some(m) = opening::esv_default_warning(ctx, &doc.org, year)?
        {
            out.notice(m.at(t.esv_annex.name()));
        }
        let filing = filing::document_filing(ctx, doc)?;
        if !filing.as_ref().is_some_and(|f| f.filed) {
            // The filed declaration of the previous period, whose rows this one takes, no longer
            // matches the data: file its clarifying declaration first.
            if h.doc_type != Some(DeclDocType::Clarifying)
                && let Some(n) = declaration::stale_previous(ctx, &doc.org, year, p)?
            {
                out.notice(n.at(rows));
            }
            if let Some(n) = changed_after_save(ctx, doc, filing.as_ref())? {
                out.notice(n.at(rows));
            }
            return Ok(());
        }
        if let Some(m) = filed_correction(ctx, doc, year, p, h.submit_by, filing.as_ref())? {
            out.notice(Notice::new(FopNotice::DeclarationFiledCorrection, m).at(rows));
        }
        Ok(())
    }

    /// A posted declaration judges its saved version, since it is not posted again. So «Дані
    /// змінилися після подання», and for one not filed yet «Дані обліку змінилися після запису», is
    /// the document's kept verdict: the form shows it (`doc.get`), and it is judged again only when
    /// a class of the data it read changes (documents of money and income of the period, the
    /// journal of submissions).
    fn judges(&self) -> bool {
        true
    }

    fn judge(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
    ) -> Result<module_sdk_ledger::DocJudgement> {
        let h = DeclarationHeader::read_draft(&doc.header);
        let year = doc.header.read(DeclarationHeader::F.year)?;
        let (Some(Ok(year)), Some(p)) = (
            year.map(|y| year_field(y, DeclarationHeader::F.year.name(), "")),
            h.value.period_type,
        ) else {
            return Ok(module_sdk_ledger::DocJudgement::default());
        };
        let filing = filing::document_filing(ctx, doc)?;
        if !filing.as_ref().is_some_and(|f| f.filed) {
            let changed = changed_after_save(ctx, doc, filing.as_ref())?;
            return Ok(module_sdk_ledger::DocJudgement {
                stale_calculation: changed
                    .map(|n| n.at(DeclarationTables::F.rows.name()).into_field_error()),
                ..Default::default()
            });
        }
        Ok(module_sdk_ledger::DocJudgement {
            stale_calculation: filed_correction(
                ctx,
                doc,
                year,
                p,
                h.value.submit_by,
                filing.as_ref(),
            )?
            // Answers the same question as the posting (`check`), with the same code.
            .map(|text| {
                Notice::on(
                    FopNotice::DeclarationFiledCorrection,
                    FieldError::new(DeclarationTables::F.rows.name(), text),
                )
                .into_field_error()
            }),
            ..Default::default()
        })
    }

    /// What the document shows of its filing: the state of its report in the journal of
    /// submissions and its own part in it (`extra.filing`).
    fn extra_json(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
    ) -> Result<Option<serde_json::Value>> {
        /// `extra` of a declaration: its filing.
        #[derive(serde::Serialize)]
        struct FilingExtra {
            filing: filing::DocumentFiling,
        }
        filing::document_filing(ctx, doc)?
            .map(|filing| {
                serde_json::to_value(FilingExtra { filing })
                    .map_err(|e| Error::internal(format!("стан подання декларації: {e}")))
            })
            .transpose()
    }

    fn post(&self, _ctx: &PostingCtx<'_>, _doc: &Document) -> Result<MovementSet> {
        Ok(MovementSet::new())
    }
}

/// The structural invariants of both declarations (`module_sdk_ledger::typed::DocInvariants`): the
/// year of the reporting period, the filled rows and the date of filing. One document type serves
/// both kinds ([`DeclarationDoc`]), so each kind registers the same checks; the pipeline runs them
/// on posting with the generic checks, all errors at once (1001).
fn check_declaration(
    header: &<DeclarationHeader as FieldSet>::Draft,
    tables: &<DeclarationTables as module_sdk_ledger::typed::TableSet>::Draft,
    e: &mut Vec<FieldError>,
) {
    let f = DeclarationHeader::F;
    let h = header;
    if !h.year.is_some_and(|y| (2015..=2100).contains(&y)) {
        e.push(FieldError::new(
            f.year.name(),
            "Вкажіть рік звітного періоду",
        ));
    }
    if tables.rows.is_empty() {
        let text = match h.fill_problem.as_deref() {
            Some(why) if !why.is_empty() => why.to_string(),
            Some(_) | None => "Декларацію не заповнено: перевірте рік і звітний період".to_string(),
        };
        e.push(FieldError::new(DeclarationTables::F.rows.name(), text));
    }
}

/// «Звітна нова» and «уточнююча» stay on their sides of the last day of filing. A «звітна нова»
/// exists only up to the last day (п. 50.1 ПКУ, last paragraph: without the penalty). That a
/// clarifying one is rejected up to that day is not the Code's wording but the reading of the DPS
/// (ЗІР 129.02 № 36985, 107.01.07 № 40669), the same rule as for the VAT correction (1006 with
/// advice to file a «звітна нова»). A declaration that corrects a filed one and is dated up to the
/// last day `submit_by` replaces it as a «звітна нова»; after that day it is a clarifying one. The
/// date of a declaration is the day it is made for filing.
fn correction_on_its_day(doc: &Document, out: &mut DocChecks) -> Result<()> {
    let f = DeclarationHeader::F;
    let (Some(kind), Some(by)) = (
        stored_field(doc, f.doc_type)?,
        stored_field(doc, f.submit_by)?,
    ) else {
        return Ok(());
    };
    let wanted = filing::correction(by, doc.date);
    let by_ua = module_sdk_ledger::kernel::format_date_ua(by);
    let on = module_sdk_ledger::kernel::format_date_ua(doc.date);
    match (kind, wanted) {
        (DeclDocType::Clarifying, DocState::New) => {
            out.error(FieldError::new(
                f.doc_type.name(),
                format!(
                    "Декларація від {on} — до граничного строку подання ({by_ua}): помилку поданої декларації виправляє «звітна нова», без штрафу (п. 50.1 ПКУ); уточнююча подається після строку (ЗІР 107.01.07)"
                ),
            ));
        }
        (DeclDocType::ReportNew, DocState::Clarifying) => {
            out.error(FieldError::new(
                f.doc_type.name(),
                format!(
                    "«Звітна нова» декларація подається до граничного строку подання ({by_ua}). Після нього (декларація від {on}) помилку виправляє уточнююча декларація (п. 50.1 ПКУ)"
                ),
            ));
        }
        _ => {}
    }
    Ok(())
}

/// The group of a FOP of groups 1–2 whose declaration of `year` is annual (п. 296.2 ПКУ); `None`
/// for a legal entity, group 3 and a year of the quarterly term (a move to group 2 or 3, the
/// general system).
fn annual_group(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    year: Year,
) -> Result<Option<Group>> {
    if org_kind(ctx, org)? == OrgKind::Legal {
        return Ok(None);
    }
    let timeline = Timeline::load(ctx, org)?;
    if timeline.quarterly_year(year) {
        return Ok(None);
    }
    Ok(timeline
        .periods(year.first_day(), year.last_day())
        .iter()
        .rev()
        .find_map(|(_, _, s)| s.group.filter(|g| s.is_single() && g.is_fixed())))
}

/// A declaration of groups 1–2 covers the year: another period is only for a certificate of income
/// (п. 296.2, 296.8 ПКУ), so its type is «Довідково». Returns the message for a declaration that
/// breaks this.
fn not_annual(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Option<String>> {
    let f = DeclarationHeader::F;
    let period = stored_field(doc, f.period_type)?;
    let reference = stored_field(doc, f.doc_type)? == Some(DeclDocType::Reference);
    if reference || period.is_none_or(|p| p == DeclPeriod::Year) {
        return Ok(None);
    }
    Ok(
        annual_group(ctx, &doc.org, fill::year_of(doc)?)?.map(|group| {
            format!(
                "ФОП групи {} подає декларацію за рік (п. 296.2 ПКУ): виберіть «Рік». За інший період — лише тип «Довідково», для довідки про доходи (п. 296.8 ПКУ). Якщо ви перейшли до іншої групи чи на загальну систему, спершу проведіть «Податковий статус»",
                group.number()
            )
        }),
    )
}

/// [`not_annual`] of a posting. A declaration of a quarter that is already posted is only named:
/// its month is posted again after an update as it is. The stored document is here already the
/// version being posted, so a change of the posted one is refused before it is stored
/// ([`changed_to_not_annual`]).
fn annual_period(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    out: &mut DocChecks,
) -> Result<()> {
    let Some(text) = not_annual(ctx, doc)? else {
        return Ok(());
    };
    let field = DeclarationHeader::F.period_type.name();
    if ctx.document_opt(&doc.id)?.is_some_and(|d| d.is_posted()) {
        let notice = Notice::new(FopNotice::DeclarationPeriodOfAnnualGroup, text);
        out.notice(notice.at(field));
    } else {
        out.error(FieldError::new(field, text));
    }
    Ok(())
}

/// Refuses a posted declaration whose organization, year, period or type is changed so that it is
/// [`not_annual`], as a new one. Runs while the stored document is still the posted version.
fn changed_to_not_annual(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<()> {
    let f = DeclarationHeader::F;
    let Some(posted) = ctx.document_opt(&doc.id)?.filter(Document::is_posted) else {
        return Ok(());
    };
    let same = posted.org == doc.org
        && stored_field(&posted, f.year)? == stored_field(doc, f.year)?
        && stored_field(&posted, f.period_type)? == stored_field(doc, f.period_type)?
        && stored_field(&posted, f.doc_type)? == stored_field(doc, f.doc_type)?;
    if same {
        return Ok(());
    }
    match not_annual(ctx, doc)? {
        Some(text) => Err(Error::field(f.period_type.name(), text)),
        None => Ok(()),
    }
}

/// [`check_declaration`] for each kind of the declaration.
macro_rules! declaration_invariants {
    ($($kind:ty),* $(,)?) => {$(
        impl DocInvariants for $kind {
            type Reading = DocDraft<$kind>;

            fn check_reads(
                doc: &Self::Reading,
                _ctx: &dyn module_sdk_ledger::PostingReads,
                errors: &mut Vec<FieldError>,
            ) -> Result<()> {
                doc.strict_problems()?;
                check_declaration(&doc.header, &doc.tables, errors);
                Ok(())
            }
        }
    )*};
}

declaration_invariants!(FopDeclaration, LegalDeclaration);

/// Registers both declaration types with their invariants and the print form of the declaration.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(DeclarationDoc { legal: false })
        .typed::<FopDeclaration>()
        .invariants();
    m.menu(Menu::place(
        ItemRef::of::<FopDeclaration>(),
        meta::placement(false),
    ));
    m.document(DeclarationDoc { legal: true })
        .typed::<LegalDeclaration>()
        .invariants();
    m.menu(Menu::place(
        ItemRef::of::<LegalDeclaration>(),
        meta::placement(true),
    ));
    print::fop_declaration_form::register(m);
    // Both declarations mark their filing with a mark of the document in the journal of
    // submissions.
    for doc_type in [FopDeclaration::CODE, LegalDeclaration::CODE] {
        m.contribute::<filing::FiledDocuments>(filing::FiledDocument {
            doc_type,
            of: Arc::new(|_, doc| report_of(doc)),
            figures: Arc::new(figures_of),
        });
    }
}

/// The refusal of a change of a declaration filed with the ДПС (п. 50.1 ПКУ).
fn filed_text(stored: &Document) -> String {
    format!(
        "Декларацію {} подано до ДПС: її не змінюють. Для виправлення складіть нову декларацію з типом «уточнююча» або «звітна нова» (п. 50.1 ПКУ)",
        stored.number
    )
}

/// The stored version of `doc`, if it is filed with the ДПС (fill runs before the document is
/// written). A change to the rows of a filed declaration is rejected (п. 50.1 ПКУ). The filing is
/// not a field of the document; the journal of submissions keeps it.
fn filed_unchanged(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Document>> {
    let rows = DeclarationTables::F.rows.name();
    let stored = match ctx.document_opt(&doc.id)? {
        Some(d) if is_filed(ctx, &d)? => d,
        _ => return Ok(None),
    };
    if table_rows(&stored, rows) != table_rows(doc, rows) {
        return Err(Error::business(filed_text(&stored)));
    }
    Ok(Some(stored))
}

/// The tax and the levy to pay of the declaration, by the XSD tags of its form (the columns 3 % and
/// 5 % of J0103509 are one sum in the document).
fn figures_of(doc: &Document) -> Result<Vec<filing::Figure>> {
    let columns: &[&str] = if doc.doc_type == LegalDeclaration::CODE {
        &["G3", "G4"]
    } else {
        &["G3"]
    };
    let rows = rows_of(doc)?;
    Ok([Meaning::TaxPayable, Meaning::LevyPayable]
        .into_iter()
        .map(|m| {
            let line = rows.code(m);
            filing::Figure {
                tags: columns.iter().map(|c| format!("R0{line}{c}")).collect(),
                amount: rows.get(m),
                line,
            }
        })
        .collect())
}

/// «Дані обліку змінилися після запису» of a declaration that is not marked filed: it keeps the
/// rows of the moment it was written, while its print and its file take the books as they are, so a
/// change of the books afterwards makes it stale until it is filled and posted again. When the
/// report of the period is filed already, the changed data need a correction of the filed one
/// (п. 50.1 ПКУ). `None` if the rows are those of the books.
fn changed_after_save(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    filing: Option<&filing::DocumentFiling>,
) -> Result<Option<Notice>> {
    if table_rows(doc, DeclarationTables::F.rows.name()).is_empty() {
        return Ok(None);
    }
    let mut fresh = doc.clone();
    if module_sdk_ledger::unless_refused(fill_document(ctx, &mut fresh))?.is_none() {
        return Ok(None);
    }

    let (saved, now) = (rows_of(doc)?, rows_of(&fresh)?);
    let mut diffs = Vec::new();
    let (tax_row, levy_row) = (
        now.code(Meaning::TaxPayable),
        now.code(Meaning::LevyPayable),
    );
    for (s, n) in saved.lines().into_iter().zip(now.lines()) {
        let (code, a, b) = (n.code, s.value, n.value);
        if a != b && (code == tax_row || code == levy_row || diffs.len() < 3) {
            diffs.push(format!(
                "ряд. {code}: у декларації {}, за даними обліку {}",
                module_sdk_ledger::kernel::format_amount_ua(a),
                module_sdk_ledger::kernel::format_amount_ua(b)
            ));
        }
    }
    if diffs.is_empty() {
        return Ok(None);
    }

    let diffs = diffs.join("; ");
    let text = if filing.is_some_and(|f| f.report.is_filed()) {
        format!(
            "Звіт за цей період уже подано, а дані обліку змінилися після запису декларації ({diffs}). Якщо подано суми цієї декларації, позначте її поданою і складіть «звітну нову» (до граничного строку) або уточнюючу декларацію (п. 50.1 ПКУ)"
        )
    } else {
        format!(
            "Дані обліку змінилися після запису декларації ({diffs}): натисніть «Заповнити за даними обліку» і проведіть декларацію ще раз; друк і файл для ДПС — уже за даними обліку"
        )
    };
    Ok(Some(Notice::new(
        FopNotice::DeclarationChangedAfterSave,
        text,
    )))
}

/// What to do with a filed declaration whose period changed only by a refund recorded after it.
fn refunded_text(
    year: Year,
    p: crate::domain::decl_period::DeclPeriod,
    submit_by: Option<Date>,
    diffs: &[String],
) -> String {
    let after = match submit_by {
        Some(by) => format!(
            "Після граничного строку подання {}",
            module_sdk_ledger::kernel::format_date_ua(by)
        ),
        None => "Після граничного строку подання".to_string(),
    };
    format!(
        "Аванс цього періоду повернуто після {}: подана декларація правильна, «звітна нова» не потрібна (ЗІР 107.01.07 № 44167). {after}, але до подання декларації за наступний період, складіть уточнюючу ({}) (ЗІР 107.01.07 № 42109)",
        module_sdk_ledger::kernel::format_date_ua(p.end(year)),
        diffs.join("; ")
    )
}

/// «Дані змінилися після подання» of the filed declaration `doc`: the filed tax and levy rows are
/// compared with the current data. A difference needs a correction, a «звітна нова» until the last
/// day of filing and a clarifying one after it (п. 50.1 ПКУ, the same rule as in the journal of
/// submissions). `None` if the data are as filed, or if a later filed declaration of the period (a
/// «звітна нова» or a clarifying one) corrects this one.
fn filed_correction(
    ctx: &dyn PostingReads,
    doc: &Document,
    year: Year,
    p: crate::domain::decl_period::DeclPeriod,
    submit_by: Option<Date>,
    filing: Option<&module_sdk_ledger::xml::filing::DocumentFiling>,
) -> Result<Option<String>> {
    if filing.is_some_and(|f| f.superseded) {
        return Ok(None);
    }
    let now = declaration::declaration_current(ctx, &doc.org, year, p)?;
    let filed = rows_of(doc)?;
    let changes = changes_of_payable(&filed, &now);
    if changes.is_empty() {
        return Ok(None);
    }
    let diffs: Vec<String> = changes.iter().map(ChangeOfPayable::rows).collect();
    // The reporting declaration keeps an advance refunded after the period: a «звітна нова» would
    // carry the same rows, only a clarifying one after the last day of filing takes it out
    // (a provisional decision).
    let reported = declaration::declaration(ctx, &doc.org, year, p)?;
    if [Meaning::TaxPayable, Meaning::LevyPayable]
        .iter()
        .all(|m| reported.rows.get(*m) == filed.get(*m))
    {
        return Ok(Some(refunded_text(year, p, submit_by, &diffs)));
    }
    // The check reads no business date: the rule (`module_sdk_ledger::xml::filing::correction`) is
    // named with its day.
    let before = match submit_by {
        Some(by) => format!(
            ", а до граничного строку подання {} — «звітна нова»",
            module_sdk_ledger::kernel::format_date_ua(by)
        ),
        None => String::new(),
    };
    let totals: Vec<String> = changes.iter().map(ChangeOfPayable::total).collect();
    Ok(Some(format!(
        "Дані змінилися після подання: потрібна уточнююча декларація ({}){before} (п. 50.1 ПКУ). За даними обліку {}",
        diffs.join("; "),
        totals.join(", ")
    )))
}

/// A sum to pay of a filed declaration that differs from the books.
struct ChangeOfPayable {
    what: &'static str,
    code: String,
    filed: Amount,
    now: Amount,
}

impl ChangeOfPayable {
    fn rows(&self) -> String {
        format!(
            "ряд. {}: подано {}, за даними обліку {}",
            self.code,
            format_amount_ua(self.filed),
            format_amount_ua(self.now)
        )
    }

    fn total(&self) -> String {
        if self.now < self.filed {
            let less = format_amount_ua(self.filed - self.now);
            format!("{} менший на {less}", self.what)
        } else {
            let more = format_amount_ua(self.now - self.filed);
            format!("{} більший на {more}", self.what)
        }
    }
}

/// The tax and the levy to pay that differ between the filed rows and the books.
fn changes_of_payable(filed: &DeclRows, now: &declaration::Declaration) -> Vec<ChangeOfPayable> {
    [
        (Meaning::TaxPayable, "єдиний податок"),
        (Meaning::LevyPayable, "військовий збір"),
    ]
    .into_iter()
    .map(|(m, what)| ChangeOfPayable {
        what,
        code: now.rows.code(m),
        filed: filed.get(m),
        now: now.get(m),
    })
    .filter(|c| c.filed != c.now)
    .collect()
}
