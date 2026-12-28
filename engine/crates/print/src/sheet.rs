//! [`Sheet`]: the print form of a primary document no blank is approved for. Ст. 9 ч. 2 Закону
//! № 996-XIV lets the enterprise compose such a form itself and names the details it must have: the
//! name of the document, the date, the name of the enterprise, the content, the volume and the unit
//! of the operation, the persons responsible for it and their signatures. The sheet has a place for
//! each of them, so a module fills the content and lays nothing out:
//!
//! ```ignore
//! let mut sheet = Sheet::of(ctx, doc, "Виробниче замовлення")?;
//! sheet.info("Підрозділ", division).lines(table).accountant("Бухгалтер");
//! sheet.source(doc)
//! ```
//!
//! A form that repeats an approved blank, or whose layout differs, has its own template.

use engine::prelude::*;
use engine::print::Party;
use kernel::{CurAmount, SignatoryName};
use serde::Serialize;

use crate::commission::{Member, places};
use crate::count_receipt::CountReceipt;
use crate::data::{self, Frame, LANDSCAPE_WIDTH_MM, PORTRAIT_WIDTH_MM, Signature, Table};
use crate::generic::entries_table_of;
use crate::{format, words};

const TEMPLATE: &str = include_str!("../typ/sheet.typ");

/// «ЗАТВЕРДЖУЮ» of the head of the organization (`approve-block` of `lib.typ`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Approve {
    position: String,
    name: SignatoryName,
}

/// The amount of the document in words, with its label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Words {
    label: String,
    text: String,
}

/// A second table of the sheet, under its own heading.
#[derive(Debug, Clone, Serialize)]
struct Appendix {
    title: String,
    table: Table,
}

/// The data of `sheet.typ`.
#[derive(Debug, Clone, Serialize)]
pub struct Sheet {
    frame: Frame,
    /// The organization that draws the document up.
    pub org: Party,
    approve: Option<Approve>,
    title: String,
    number: String,
    date: String,
    /// `[label, value]` lines under the title; a line without a value is not printed.
    info: Vec<(String, String)>,
    /// The content of the operation in sentences, above the table.
    text: Vec<String>,
    /// What the materially responsible person signs before a count.
    receipts_before: Vec<CountReceipt>,
    lines: Option<Table>,
    appendix: Option<Appendix>,
    totals: Vec<(String, String)>,
    words: Option<Words>,
    /// Sentences under the table: a conclusion, the norm of the calculation.
    notes: Vec<String>,
    entries: Option<Table>,
    comment: String,
    signatures: Vec<Signature>,
    /// What the materially responsible person signs after a count.
    receipts_after: Vec<CountReceipt>,
}

impl Sheet {
    /// The sheet of `doc` named `title`: the organization, the number, the date and the comment.
    pub fn of(ctx: &PrintCtx<'_>, doc: &Document, title: &str) -> Result<Self> {
        Ok(Sheet {
            frame: Frame::document(ctx, doc, title),
            org: ctx.organization(&doc.org, doc.date)?,
            approve: None,
            title: title.to_string(),
            number: doc.number.trim().to_string(),
            date: format::date_long(doc.date),
            info: Vec::new(),
            text: Vec::new(),
            receipts_before: Vec::new(),
            lines: None,
            appendix: None,
            totals: Vec::new(),
            words: None,
            notes: Vec::new(),
            entries: None,
            comment: doc.comment.trim().to_string(),
            signatures: Vec::new(),
            receipts_after: Vec::new(),
        })
    }

    /// Turns the page to landscape, for a wide table. Called before the tables are set.
    pub fn landscape(&mut self) -> &mut Self {
        self.frame.landscape = true;
        self
    }

    /// The width a table of the sheet is fitted to.
    fn width(&self) -> u32 {
        if self.frame.landscape {
            LANDSCAPE_WIDTH_MM
        } else {
            PORTRAIT_WIDTH_MM
        }
    }

    /// Adds «ЗАТВЕРДЖУЮ» of the head of the organization.
    pub fn approved(&mut self) -> &mut Self {
        self.approve = Some(Approve {
            position: data::head_position(&self.org).to_string(),
            name: self.org.director_name.clone(),
        });
        self
    }

    /// Adds a line `label: value` under the title.
    pub fn info(&mut self, label: &str, value: impl Into<String>) -> &mut Self {
        self.info.push((label.to_string(), value.into()));
        self
    }

    /// Adds a paragraph above the table.
    pub fn text(&mut self, text: impl Into<String>) -> &mut Self {
        self.text.push(text.into());
        self
    }

    /// Sets the table of the document, fitted to the page.
    pub fn lines(&mut self, mut table: Table) -> &mut Self {
        table.fit_width(self.width());
        self.lines = Some(table);
        self
    }

    /// Adds a second table under the first one, with the heading `title`.
    pub fn appendix(&mut self, title: &str, mut table: Table) -> &mut Self {
        table.fit_width(self.width());
        self.appendix = Some(Appendix {
            title: title.to_string(),
            table,
        });
        self
    }

    /// Adds the receipts of the materially responsible person of a count: the one given before it,
    /// above the table, and those given after it, under the signatures of the commission.
    pub fn count_receipts(&mut self, before: CountReceipt, after: Vec<CountReceipt>) -> &mut Self {
        self.receipts_before = vec![before];
        self.receipts_after = after;
        self
    }

    /// Adds a line of totals under the table.
    pub fn total(&mut self, label: &str, value: impl Into<String>) -> &mut Self {
        self.totals.push((label.to_string(), value.into()));
        self
    }

    /// Prints `amount` in words after `label`.
    pub fn in_words(&mut self, label: &str, amount: CurAmount) -> &mut Self {
        self.words = Some(Words {
            label: label.to_string(),
            text: words::words(amount),
        });
        self
    }

    /// Adds a paragraph under the totals.
    pub fn note(&mut self, text: impl Into<String>) -> &mut Self {
        self.notes.push(text.into());
        self
    }

    /// Adds the entries of `doc` as the mark of the accounting: the stored ones of a posted
    /// document, the planned ones of a draft. A document without entries prints none.
    pub fn entries(&mut self, ctx: &PrintCtx<'_>, doc: &Document) -> Result<&mut Self> {
        let entries = ctx.document_entries(doc)?;
        self.entries = (!entries.is_empty()).then(|| entries_table_of(&entries, self.width()).0);
        Ok(self)
    }

    /// Adds a signature.
    pub fn sign(&mut self, signature: Signature) -> &mut Self {
        self.signatures.push(signature);
        self
    }

    /// Adds the signatures of a commission, the chairman first.
    pub fn commission(&mut self, members: &[Member]) -> &mut Self {
        self.signatures.extend(places(members));
        self
    }

    /// Adds the signature of the chief accountant for `role` (none for an entrepreneur without an
    /// accountant, [`Signature::accountant`]).
    pub fn accountant(&mut self, role: &str) -> &mut Self {
        self.signatures
            .extend(Signature::accountant(role, &self.org));
        self
    }

    /// The source of the form, with the file named after the document.
    pub fn source(&self, doc: &Document) -> Result<PrintSource> {
        data::source(TEMPLATE, self, data::document_file_name(&self.title, doc))
    }
}
