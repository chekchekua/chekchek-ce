//! The versions of «Форма обліку товарних запасів» of an entrepreneur (Порядок № 496): the forms of
//! one period and place in the order of their versions, the records the books give now and the
//! difference of the last posted version from them.

use module_sdk_ledger::PostingReads;
use module_sdk_ledger::kernel::{format_amount_ua, format_date_ua};
use module_sdk_ledger::kinds::Warehouse;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Link, Ref, TypedRow};

use crate::documents::fop_goods_stock_sheet::{
    GoodsStockSheet, SheetHeader, SheetLine, SheetTables, SheetTotals, next_version_lines,
};
use crate::queries::goods_stock::{GoodsRecord, party_text, records};
use crate::rules::notices::FopNotice;

/// What a form covers: its versions are numbered within it. Без місця — уся діяльність.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Covers {
    pub from: Date,
    pub to: Date,
    pub place: Option<Ref<Warehouse>>,
}

impl Covers {
    /// The period and the place of a document; `None` while its period is blank.
    pub fn of(doc: &Document) -> Result<Option<Covers>> {
        let f = SheetHeader::F;
        let period = doc
            .header
            .read(f.period_from)?
            .zip(doc.header.read(f.period_to)?);
        let place = doc.header.read(f.warehouse)?;
        Ok(period.map(|(from, to)| Covers { from, to, place }))
    }
}

/// The version of a form that was posted at least once: the number stays with a form whose posting
/// was cancelled.
pub fn version_of(doc: &Document) -> Result<Option<i64>> {
    doc.totals.read(SheetTotals::F.sheet_version)
}

/// The forms of `org` for `covers` that have a version, whatever their status.
fn versions(ctx: &dyn PostingReads, org: &Id, covers: &Covers) -> Result<Vec<(i64, Document)>> {
    let mut out = Vec::new();
    for doc in ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![GoodsStockSheet::CODE.into()]),
        ..Default::default()
    })? {
        if let Some(version) = version_of(&doc)?
            && Covers::of(&doc)?.as_ref() == Some(covers)
        {
            out.push((version, doc));
        }
    }
    out.sort_by_key(|(version, _)| *version);
    Ok(out)
}

/// The number of the next version: the numbers of cancelled forms are not given again.
pub fn next_version(ctx: &dyn PostingReads, org: &Id, covers: &Covers) -> Result<i64> {
    Ok(match versions(ctx, org, covers)?.last() {
        Some((last, _)) => last + 1,
        None => 1,
    })
}

/// The last posted form for `covers`.
pub fn last_posted(
    ctx: &dyn PostingReads,
    org: &Id,
    covers: &Covers,
) -> Result<Option<(i64, Document)>> {
    Ok(versions(ctx, org, covers)?
        .into_iter()
        .rfind(|(_, doc)| doc.is_posted() && !doc.deletion_mark))
}

/// The records of the next version: those of the last posted one with what has changed since marked
/// in them.
pub fn next_lines(ctx: &dyn PostingReads, org: &Id, covers: &Covers) -> Result<Vec<SheetLine>> {
    let now = lines(ctx, org, covers)?;
    Ok(match last_posted(ctx, org, covers)? {
        Some((_, last)) => next_version_lines(last.table(SheetTables::F.records)?, now),
        None => now,
    })
}

/// The records the books give now.
fn lines(ctx: &dyn PostingReads, org: &Id, covers: &Covers) -> Result<Vec<SheetLine>> {
    records(ctx, org, covers.place, (covers.from, covers.to))?
        .into_iter()
        .map(|record| line(ctx, record))
        .collect()
}

fn line(ctx: &dyn PostingReads, r: GoodsRecord) -> Result<SheetLine> {
    Ok(SheetLine {
        record_number: i64::try_from(r.number)
            .map_err(|e| Error::internal(format!("номер запису форми: {e}")))?,
        record_date: r.date,
        paper_kind: r.paper_kind,
        paper_date: r.paper_date,
        paper_number: r.paper_number,
        party: r.party.map(|id| party_text(ctx, &id)).transpose()?,
        received_value: r.received,
        issued_value: r.issued,
        remark: None,
        document: Some(Link::new(r.document)),
    })
}

/// Whether the records are the same and the same of them are cancelled; the rest of the remarks is
/// the entrepreneur's own.
pub fn same(a: &[SheetLine], b: &[SheetLine]) -> bool {
    let bare = |l: &SheetLine| {
        let annulled = l.is_annulled();
        let l = SheetLine {
            remark: None,
            ..l.clone()
        };
        (l, annulled)
    };
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| bare(a) == bare(b))
}

/// The sums of графи 7 and 8 without the cancelled records.
pub fn sums(lines: &[SheetLine]) -> (Amount, Amount) {
    let valid = || lines.iter().filter(|l| !l.is_annulled());
    (
        valid().filter_map(|l| l.received_value).sum(),
        valid().filter_map(|l| l.issued_value).sum(),
    )
}

/// The notice that the books no longer give the records of the last posted form for `covers`.
pub fn changed(ctx: &dyn PostingReads, org: &Id, covers: &Covers) -> Result<Option<Notice>> {
    let Some((version, doc)) = last_posted(ctx, org, covers)? else {
        return Ok(None);
    };
    let saved = doc.table(SheetTables::F.records)?;
    let now = lines(ctx, org, covers)?;
    if same(&saved, &next_version_lines(saved.clone(), now.clone())) {
        return Ok(None);
    }
    Ok(Some(
        Notice::new(
            FopNotice::GoodsStockSheetChanged,
            format!(
                "Дані обліку відрізняються від форми, сформованої {} (версія {version}): {}. Сформуйте нову версію",
                format_date_ua(doc.date),
                differences(&saved, &now),
            ),
        )
        .at(SheetTables::F.records.name()),
    ))
}

/// How many changed records a message names; the rest is a number.
const NAMED_RECORDS: usize = 3;

/// What differs between the records of a form and those of the books: the totals and the number of
/// the records if they differ, otherwise the changed records with the old and the new value of each
/// column. The cancelled records of the form do not count.
fn differences(saved: &[SheetLine], now: &[SheetLine]) -> String {
    let valid: Vec<&SheetLine> = saved.iter().filter(|l| !l.is_annulled()).collect();
    let ((received, issued), (received_now, issued_now)) = (sums(saved), sums(now));
    if valid.len() != now.len() || (received, issued) != (received_now, issued_now) {
        return format!(
            "надійшло {} — за даними обліку {}, вибуло {} — за даними обліку {}, записів {} — за даними обліку {}",
            format_amount_ua(received),
            format_amount_ua(received_now),
            format_amount_ua(issued),
            format_amount_ua(issued_now),
            valid.len(),
            now.len(),
        );
    }

    // A corrected record of a later version stands at the end, so the unchanged ones are paired by
    // what they say and the changed ones in their order.
    let mut added: Vec<&SheetLine> = now.iter().collect();
    let gone: Vec<&SheetLine> = valid
        .into_iter()
        .filter(
            |old| match added.iter().position(|new| new.is_same_record(old)) {
                Some(same) => {
                    added.remove(same);
                    false
                }
                None => true,
            },
        )
        .collect();
    let changed: Vec<String> = gone
        .into_iter()
        .zip(added)
        .map(|(old, new)| record_changes(old, new))
        .collect();
    let mut text = changed
        .iter()
        .take(NAMED_RECORDS)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    if changed.len() > NAMED_RECORDS {
        text.push_str(&format!(
            "; ще змінених записів — {}",
            changed.len() - NAMED_RECORDS
        ));
    }
    text
}

/// «запис 27: номер документа був ПЗ-1208, тепер ПЗ-1208/1»; the
/// same values with another document are said so.
fn record_changes(old: &SheetLine, new: &SheetLine) -> String {
    let money = |v: Option<Amount>| match v {
        Some(v) => format_amount_ua(v),
        None => "—".to_string(),
    };
    let text = |v: &Option<String>| v.clone().unwrap_or_else(|| "—".to_string());
    let columns = [
        (
            "дата запису",
            format_date_ua(old.record_date),
            format_date_ua(new.record_date),
        ),
        (
            "вид документа",
            old.paper_kind.clone(),
            new.paper_kind.clone(),
        ),
        (
            "дата документа",
            format_date_ua(old.paper_date),
            format_date_ua(new.paper_date),
        ),
        (
            "номер документа",
            old.paper_number.clone(),
            new.paper_number.clone(),
        ),
        (
            "постачальник або отримувач",
            text(&old.party),
            text(&new.party),
        ),
        (
            "вартість товару, що надійшов",
            money(old.received_value),
            money(new.received_value),
        ),
        (
            "вартість товару, що вибув",
            money(old.issued_value),
            money(new.issued_value),
        ),
    ];

    let changed: Vec<String> = columns
        .into_iter()
        .filter(|(_, was, is)| was != is)
        .map(|(what, was, is)| format!("{what}: було {was}, тепер {is}"))
        .collect();

    let what = if changed.is_empty() {
        "ті самі дані має інший документ".to_string()
    } else {
        changed.join(", ")
    };
    format!("запис {} — {what}", old.record_number)
}
