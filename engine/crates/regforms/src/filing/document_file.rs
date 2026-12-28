//! The declaration document behind an exported file. A declaration goes to the DPS as a file, and
//! its document keeps the rows that were filed. A file and a document with the same amounts are one
//! filing: the receipt of the file marks the document too ([`confirm_document`]), so the document
//! is protected and compared with the books however the filing was noted. A document with other
//! amounts is not what the file filed ([`differs`]).

use engine::audit::AuditEntity;
use std::sync::Arc;

use chrono::NaiveDate;
use engine::{Document, Error, Result, WriteCtx};
use kernel::{Amount, Id};

use super::{FiledDocuments, Mark, book, files, mark_problems, report_of, write_mark};
use crate::filed;
use crate::journal::{self, Fact, Submission};

/// An amount of a declaration document and its place in the file of the form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Figure {
    /// The number of the line on the form.
    pub line: String,
    /// The XSD tags whose sum the document keeps (the columns of the line).
    pub tags: Vec<String>,
    pub amount: Amount,
}

/// The amounts of a document that tell its file from another: the tax and the levy to pay.
pub type FiguresOfFn = Arc<dyn Fn(&Document) -> Result<Vec<Figure>> + Send + Sync>;

/// How the exported `file` differs from the document `doc` («ряд. 14: у документі 1,00, у файлі
/// 2,00»); `None` if the amounts are the same.
pub(super) fn differs(
    reads: &dyn engine::BoundedReads,
    doc: &Document,
    file: &Fact,
) -> Result<Option<String>> {
    let figures = match reads
        .contributions::<FiledDocuments>()
        .iter()
        .find(|c| c.item().doc_type == doc.doc_type)
    {
        Some(c) => (c.item().figures)(doc)?,
        None => return Ok(None),
    };
    let Some((submission, bytes)) = journal::package_files(reads, &file.id)?
        .into_iter()
        .find(|(s, _)| s.id == file.id)
    else {
        return Ok(None);
    };
    let damaged =
        |e: String| Error::internal(format!("файл журналу подань {}: {e}", submission.file_name));
    let data = filed::read_form(&submission.form, &bytes).map_err(damaged)?;
    let mut out = Vec::new();
    for f in figures {
        let mut given = Amount::ZERO;
        for tag in &f.tags {
            // The forms do not write zeros: a line that is not in the file adds nothing.
            if let Some(v) = filed::number(&data, tag).map_err(damaged)? {
                given += Amount::new(v.decimal());
            }
        }
        if given != f.amount {
            out.push(format!(
                "ряд. {}: у документі {}, у файлі {}",
                f.line,
                kernel::format_amount_ua(f.amount),
                kernel::format_amount_ua(given)
            ));
        }
    }
    Ok((!out.is_empty()).then(|| out.join("; ")))
}

/// Why a document is not marked by a file of other amounts, and what to do.
pub(super) fn other_amounts(file: &Fact, why: &str) -> String {
    let name = match &file.file_name {
        Some(name) => name,
        None => &file.form,
    };
    format!(
        "Суми документа — не ті, що у вивантаженому файлі {name} ({why}). Якщо подано файл, натисніть у документі «Заповнити за даними обліку», проведіть його ще раз і тоді позначте поданим. Якщо подано суми документа, позначте файл у «Журналі подань» як не прийнятий"
    )
}

/// The receipt of the exported `file` marks the declaration document of the same report, state and
/// amounts as filed on `filed_on`: the latest posted one that is not marked yet. Without such a
/// document only the report is filed. Runs before the receipt is written, while the file still
/// waits for it.
pub(crate) fn confirm_document(
    ctx: &mut WriteCtx<'_>,
    file: &Submission,
    filed_on: NaiveDate,
    receipt: Option<&str>,
) -> Result<()> {
    let book = book(ctx, &file.org)?;
    let Some(fact) = book.facts.iter().find(|f| f.id == file.package_id) else {
        return Ok(());
    };
    let Some(doc) = document_of(ctx, &file.org, fact, &book.facts)? else {
        return Ok(());
    };
    let mark = Mark {
        org: file.org,
        form: &fact.form,
        period: fact.period,
        key: fact.key.as_deref(),
        doc: Some(doc),
        state: fact.state,
        filed_on,
        receipt,
    };
    // A day no mark takes (it is only the receipt's) leaves the document without a mark.
    if let Some(form) = crate::registry::find(ctx, &fact.form)
        && mark_problems(ctx, &form.package, &mark)?.is_empty()
    {
        write_mark(ctx, &book, &mark)?;
        ctx.notify(AuditEntity::Document, doc, "CHANGED");
    }
    Ok(())
}

/// The latest posted document whose file is `file`, not marked in `facts` yet.
fn document_of(
    reads: &dyn engine::BoundedReads,
    org: &Id,
    file: &Fact,
    facts: &[Fact],
) -> Result<Option<Id>> {
    let types: Vec<&'static str> = reads
        .contributions::<FiledDocuments>()
        .iter()
        .map(|c| c.item().doc_type)
        .collect();
    // A declaration of a period of the year is dated in that year or later.
    let from = file.period.year_of().first_day();
    let mut found = None;
    for doc_type in types {
        for doc in reads.documents_of_period(org, doc_type, from, kernel::dates::OPEN_END)? {
            let marked = facts.iter().any(|f| files(f) && f.doc_id == Some(doc.id));
            let same = report_of(reads, &doc)?.is_some_and(|r| {
                r.form == file.form && r.period == file.period && r.state == file.state
            });
            if same && !marked && differs(reads, &doc, file)?.is_none() {
                found = Some(doc.id);
            }
        }
    }
    Ok(found)
}
