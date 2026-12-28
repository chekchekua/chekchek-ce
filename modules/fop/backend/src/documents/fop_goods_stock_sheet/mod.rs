//! «Форма обліку товарних запасів» `fop.goods_stock_sheet`: the form of the додаток to the Порядок
//! ведення обліку товарних запасів для ФОП (наказ Мінфіну від 03.09.2021 № 496) formed for a period
//! and a place of sale and kept as it was formed. The report `fop.goods_stock` shows the books of
//! today; a posted form keeps its records when a primary document is corrected later, and forming it
//! again gives the next version.
//!
//! The version is given by the first posting ([`DocumentType::derive_totals`]) and stays with the
//! document: a cancelled version keeps its number and its records, so the number always names the
//! same content. The document writes no entries and no movements.

use module_sdk_ledger::app::{ItemRef, Menu};
use module_sdk_ledger::kernel::format_date_ua;
use module_sdk_ledger::kinds::Warehouse;
use module_sdk_ledger::links::Mentions;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    AnyDoc, DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldSet, Kind, Link, Ref,
    TypedRow,
};
use module_sdk_ledger::{BoundedReads, DocJudgement, InteractiveReads, PostingReads};

use crate::model::visibility::for_fop;
use crate::queries::goods_stock_sheet::{self as sheets, Covers};

pub mod print {
    pub mod goods_stock_sheet_form;
}

module_sdk_ledger::document_kind!(
    /// «Форма обліку товарних запасів».
    pub GoodsStockSheet = "fop.goods_stock_sheet"
);
module_sdk_ledger::typed_document!(GoodsStockSheet => header = SheetHeader, tables = SheetTables, totals = SheetTotals);

/// The command of the form «Заповнити за даними обліку».
pub const FILL_COMMAND: &str = "fop.goodsStockSheet.fill";

/// The header: the period and the place of sale. The date of the document is the day the form is
/// formed.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SheetHeader {
    #[field(label = "Звітний період з")]
    pub period_from: Date,
    #[field(label = "Звітний період по")]
    pub period_to: Date,
    #[field(
        label = "Склад",
        hint = "Місце продажу чи зберігання товару. Порожнє — уся діяльність підприємця. Форму ведуть також за кожним місцем продажу окремо"
    )]
    pub warehouse: Option<Ref<Warehouse>>,
}

/// A record of the form: графи 1–9.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SheetLine {
    #[field(label = "1. № з/п", read_only)]
    pub record_number: i64,
    #[field(label = "2. Дата запису", read_only)]
    pub record_date: Date,
    #[field(label = "3. Вид первинного документа", read_only)]
    pub paper_kind: String,
    #[field(label = "4. Дата первинного документа", read_only)]
    pub paper_date: Date,
    #[field(label = "5. Номер первинного документа", read_only)]
    pub paper_number: String,
    #[field(label = "6. Постачальник або отримувач, код", read_only)]
    pub party: Option<String>,
    #[field(label = "7. Вартість товару, що надійшов, грн", read_only)]
    pub received_value: Option<Amount>,
    #[field(label = "8. Вартість товару, що вибув, грн", read_only)]
    pub issued_value: Option<Amount>,
    #[field(
        label = "9. Примітки",
        hint = "Нова версія сама ставить «анульовано», «анульовано - виправлено» і «виправлено» з номером рядка (розд. II п. 6 Порядку № 496)"
    )]
    pub remark: Option<String>,
    /// The document in the program: a later version finds by it what record a correction is of.
    #[field(label = "Документ", read_only)]
    pub document: Option<Link<Mentions, AnyDoc>>,
}

/// How the remark of a cancelled record begins (розд. II п. 6).
const ANNULLED: &str = "анульовано";

fn annuls(remark: &str) -> bool {
    remark.trim_start().starts_with(ANNULLED)
}

impl SheetLine {
    /// Whether the record is cancelled: it stays in the form, but not in its sums.
    pub fn is_annulled(&self) -> bool {
        self.remark.as_deref().is_some_and(annuls)
    }

    /// Puts the mark before the entrepreneur's own remark.
    fn mark(&mut self, mark: String) {
        self.remark = Some(match self.remark.take() {
            Some(own) => format!("{mark}; {own}"),
            None => mark,
        });
    }

    /// Whether the two are one record; the number, the remark and the marks are of a version.
    pub fn is_same_record(&self, other: &SheetLine) -> bool {
        let bare = |l: &SheetLine| SheetLine {
            record_number: 0,
            remark: None,
            ..l.clone()
        };
        bare(self) == bare(other)
    }
}

/// The records of the version after `last`, when the books give `now` (розд. II п. 6 of Порядок
/// № 496): a record that is no longer so stays in its row and is marked «анульовано», a corrected
/// one names the row with the correction, which is added at the end and names the row it corrects.
pub fn next_version_lines(last: Vec<SheetLine>, now: Vec<SheetLine>) -> Vec<SheetLine> {
    let mut out = last;
    let mut added = now;
    let mut gone = Vec::new();
    for (row, line) in out.iter().enumerate() {
        if line.is_annulled() {
            continue;
        }
        match added.iter().position(|n| n.is_same_record(line)) {
            Some(same) => {
                added.remove(same);
            }
            None => gone.push(row),
        }
    }

    // A form without records keeps the numbers of the books.
    let mut last_number = out.iter().map(|l| l.record_number).max();
    for mut line in added {
        if let Some(number) = &mut last_number {
            *number += 1;
            line.record_number = *number;
        }
        let corrected = gone
            .iter()
            .position(|row| line.document.is_some() && out[*row].document == line.document);
        if let Some(corrected) = corrected {
            let old = &mut out[gone.remove(corrected)];
            old.mark(format!(
                "{ANNULLED} - виправлено, рядок {}",
                line.record_number
            ));
            line.mark(format!("виправлено, рядок {}", old.record_number));
        }
        out.push(line);
    }
    for row in gone {
        out[row].mark(ANNULLED.to_string());
    }
    out
}

/// The table parts of the form.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct SheetTables {
    #[table(label = "Записи")]
    pub records: Vec<SheetLine>,
}

/// The totals of the form.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct SheetTotals {
    #[field(label = "Версія")]
    pub sheet_version: Option<i64>,
    #[field(label = "Надійшло товару, грн", default)]
    pub received_total: Amount,
    #[field(label = "Вибуло товару, грн", default)]
    pub issued_total: Amount,
}

/// Registers the document with its print form and its invariants.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(SheetDoc)
        .print(print::goods_stock_sheet_form::GoodsStockSheetForm)
        .typed::<GoodsStockSheet>()
        .invariants();
    m.menu(Menu::place(
        ItemRef::of::<GoodsStockSheet>(),
        Placement::new("reporting", "regulatory", 32)
            .label("Форми обліку товарних запасів")
            .visible(for_fop()),
    ));
}

/// The refusal to change the records of a version already given.
fn formed(version: i64) -> Error {
    Error::business(format!(
        "Форму вже сформовано як версію {version}: її період, місце продажу, дата й записи не змінюються. Щоб показати поточні дані обліку, створіть нову форму за той самий період — вона отримає наступний номер версії"
    ))
}

/// The version the stored document has, whatever the body sent by the client says.
fn stored_version(ctx: &dyn BoundedReads, doc: &Document) -> Result<Option<i64>> {
    match ctx.document_opt(&doc.id)? {
        Some(stored) => sheets::version_of(&stored),
        None => Ok(None),
    }
}

/// Fills the records from the books.
pub fn fill_document(ctx: &ReadCtx<'_>, doc: &mut Document) -> Result<()> {
    let covers = Covers::of(doc)?.ok_or_else(|| {
        Error::field(
            SheetHeader::F.period_from.name(),
            "Вкажіть період форми: з якого й по який день",
        )
    })?;
    let rows = sheets::next_lines(ctx, &doc.org, &covers)?
        .iter()
        .map(|line| {
            let mut row = Row::new();
            line.write(&mut row);
            row
        })
        .collect();
    doc.tables
        .insert(SheetTables::F.records.name().to_string(), rows);
    Ok(())
}

/// The document type.
pub struct SheetDoc;

impl DocumentType for SheetDoc {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            GoodsStockSheet::CODE,
            "Форма обліку товарних запасів",
            "Форми обліку товарних запасів",
        )
        .number_prefix("ФТЗ-")
        .command(
            DocumentCommand::new(FILL_COMMAND, "Заповнити за даними обліку").hint(
                "Записи — з проведених документів за період і місцем продажу, введені примітки буде очищено",
            ),
        )
        .header_of::<SheetHeader>()
        .tables_of::<SheetTables>()
        .totals_of::<SheetTotals>()
        .total_of_kind((SheetTotals::F.sheet_version.name(), "Версія"), FieldKind::Int)
    }

    fn fill_command(&self) -> Option<&'static str> {
        Some(FILL_COMMAND)
    }

    fn fill_check(&self, ctx: &dyn InteractiveReads, doc: &Document) -> Result<()> {
        match stored_version(ctx, doc)? {
            Some(version) => Err(formed(version)),
            None => Ok(()),
        }
    }

    /// The sums of the records. The version is that of the stored document: neither a copy nor the
    /// body of a call gives one.
    fn fill(&self, ctx: &dyn InteractiveReads, doc: &mut Document) -> Result<()> {
        let version = stored_version(ctx, doc)?;
        let (mut received, mut issued) = (Amount::ZERO, Amount::ZERO);
        let line = SheetLine::F;
        // Read by the fields: a row that is not filled in yet has no sums.
        for row in crate::documents::stored_rows(doc, SheetTables::F.records) {
            if row.read(line.remark)?.is_some_and(|r| annuls(&r)) {
                continue;
            }
            if let Some(value) = row.read(line.received_value)? {
                received += value;
            }
            if let Some(value) = row.read(line.issued_value)? {
                issued += value;
            }
        }
        let f = SheetTotals::F;
        doc.totals.write_opt(f.sheet_version, version);
        doc.totals.write(f.received_total, received);
        doc.totals.write(f.issued_total, issued);
        Ok(())
    }

    /// A version keeps what it was formed with, posted or cancelled.
    fn fill_on_save(&self, ctx: &dyn PostingReads, doc: &mut Document) -> Result<()> {
        let Some(stored) = ctx.document_opt(&doc.id)? else {
            return Ok(());
        };
        let Some(version) = sheets::version_of(&stored)? else {
            return Ok(());
        };
        let records = SheetTables::F.records;
        let kept = stored.org == doc.org
            && stored.date == doc.date
            && Covers::of(&stored)? == Covers::of(doc)?
            && stored.table(records)? == doc.table(records)?;
        if kept { Ok(()) } else { Err(formed(version)) }
    }

    /// The first posting gives the version.
    fn derive_totals(&self, ctx: &ReadCtx<'_>, doc: &mut Document) -> Result<()> {
        if sheets::version_of(doc)?.is_some() {
            return Ok(());
        }
        if let Some(covers) = Covers::of(doc)? {
            let version = sheets::next_version(ctx, &doc.org, &covers)?;
            doc.totals.write(SheetTotals::F.sheet_version, version);
        }
        Ok(())
    }

    /// The last posted version says when the books have changed since it was formed.
    fn judges(&self) -> bool {
        true
    }

    fn judge(&self, ctx: &dyn PostingReads, doc: &Document) -> Result<DocJudgement> {
        let mut out = DocJudgement::default();
        let Some(covers) = Covers::of(doc)? else {
            return Ok(out);
        };
        let last = sheets::last_posted(ctx, &doc.org, &covers)?;
        if last.is_some_and(|(_, last)| last.id == doc.id) {
            out.stale_calculation =
                sheets::changed(ctx, &doc.org, &covers)?.map(Notice::into_field_error);
        }
        Ok(out)
    }

    fn post(&self, _ctx: &PostingCtx<'_>, _doc: &Document) -> Result<MovementSet> {
        Ok(MovementSet::new())
    }
}

/// The period is in order and over by the day the form is formed, and the records of the first
/// posting are those the books give.
impl DocInvariants for GoodsStockSheet {
    type Reading = DocDraft<GoodsStockSheet>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let f = SheetHeader::F;
        let Some(covers) = Covers::of(&doc.doc)? else {
            return Ok(());
        };
        if covers.from > covers.to {
            errors.push(FieldError::new(
                f.period_to.name(),
                "Кінець періоду раніше за його початок",
            ));
            return Ok(());
        }
        if covers.to > doc.doc.date {
            errors.push(FieldError::new(
                f.period_to.name(),
                format!(
                    "Форму формують за дні, що минули: її дата — {}, а період — по {}",
                    format_date_ua(doc.doc.date),
                    format_date_ua(covers.to)
                ),
            ));
        }
        // The first posting gave the version to the document, not yet to its stored row.
        if stored_version(ctx, &doc.doc)?.is_some() {
            return Ok(());
        }
        let records = SheetTables::F.records;
        if !sheets::same(
            &doc.doc.table(records)?,
            &sheets::next_lines(ctx, &doc.doc.org, &covers)?,
        ) {
            errors.push(FieldError::new(
                records.name(),
                "Записи форми не збігаються з даними обліку. Натисніть «Заповнити за даними обліку»",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn line(number: i64, document: Link<Mentions, AnyDoc>, paper: &str, value: &str) -> SheetLine {
        SheetLine {
            record_number: number,
            record_date: "2026-12-08".parse().unwrap(),
            paper_kind: "Видаткова накладна".into(),
            paper_date: "2026-12-08".parse().unwrap(),
            paper_number: paper.into(),
            party: None,
            received_value: Some(value.parse().unwrap()),
            issued_value: None,
            remark: None,
            document: Some(document),
        }
    }

    fn rows(lines: &[SheetLine]) -> Vec<(i64, &str, Option<&str>)> {
        lines
            .iter()
            .map(|l| {
                (
                    l.record_number,
                    l.paper_number.as_str(),
                    l.remark.as_deref(),
                )
            })
            .collect()
    }

    /// The number of the invoice in row 27 is corrected, that of row 28 is cancelled; then the
    /// first is corrected once more.
    #[test]
    fn a_correction_keeps_the_wrong_row_and_adds_the_right_one() {
        let [a, b, c, late] = [(); 4].map(|()| Link::new(Id::new()));
        let first = next_version_lines(
            Vec::new(),
            vec![
                line(27, a, "ПЗ-1208", "51600"),
                line(28, b, "ПЗ-9", "100"),
                line(29, c, "ПЗ-10", "200"),
            ],
        );
        assert_eq!(
            rows(&first),
            [
                (27, "ПЗ-1208", None),
                (28, "ПЗ-9", None),
                (29, "ПЗ-10", None)
            ]
        );

        let second = next_version_lines(
            first,
            vec![
                line(26, late, "ПЗ-7", "300"),
                line(27, a, "ПЗ-1208/1", "51600"),
                line(28, c, "ПЗ-10", "200"),
            ],
        );
        assert_eq!(
            rows(&second),
            [
                (27, "ПЗ-1208", Some("анульовано - виправлено, рядок 31")),
                (28, "ПЗ-9", Some("анульовано")),
                (29, "ПЗ-10", None),
                (30, "ПЗ-7", None),
                (31, "ПЗ-1208/1", Some("виправлено, рядок 27")),
            ]
        );

        let third = next_version_lines(
            second,
            vec![
                line(26, late, "ПЗ-7", "300"),
                line(27, a, "ПЗ-1208/2", "51600"),
                line(28, c, "ПЗ-10", "200"),
            ],
        );
        assert_eq!(
            rows(&third)[4..],
            [
                (
                    31,
                    "ПЗ-1208/1",
                    Some("анульовано - виправлено, рядок 32; виправлено, рядок 27")
                ),
                (32, "ПЗ-1208/2", Some("виправлено, рядок 31")),
            ]
        );
    }
}
