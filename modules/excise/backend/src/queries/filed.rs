//! The posted reports № 1-ОП of an organization: the balance the next month starts with, the numbers
//! of the reports to clarify and the reports a changed item card was used in.

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::{Exact, Period};
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, FieldSet, Kind, Ref, TypedRow};

use crate::documents::turnover_report::model::{ReportHeader, ReportTables, TurnoverReport};
use crate::extensions::item::{ExciseOfItem, content};
use crate::model::catalogs::{ProductKind, ProductKindData};
use crate::rules::notices::ExciseNotice;

/// The month of a report; `None` in a draft without it.
pub fn month_of(doc: &Document) -> Result<Option<Period>> {
    doc.header.read(ReportHeader::F.month)
}

/// Whether the report was filed.
pub fn is_submitted(doc: &Document) -> Result<bool> {
    Ok(doc.header.read(ReportHeader::F.submitted_on)?.is_some())
}

/// The posted reports of `org`, or of every organization, from the oldest.
pub fn posted(ctx: &dyn PostingReads, org: Option<&Id>) -> Result<Vec<Document>> {
    let mut docs = ctx.all_documents(&DocFilter {
        org: org.copied(),
        types: Some(vec![TurnoverReport::CODE.into()]),
        status: Some(DocStatus::Posted),
        ascending: true,
        ..Default::default()
    })?;
    docs.retain(|doc| !doc.deletion_mark);
    Ok(docs)
}

/// The posted reports of a month without `except`, from the oldest: the last one holds its numbers.
pub fn of_month(
    ctx: &dyn PostingReads,
    org: &Id,
    month: Period,
    except: Option<AnyDocRef>,
) -> Result<Vec<Document>> {
    let mut out = Vec::new();
    for doc in posted(ctx, Some(org))? {
        if Some(AnyDocRef(doc.id)) != except && month_of(&doc)? == Some(month) {
            out.push(doc);
        }
    }
    Ok(out)
}

/// Графа 13 of the last report of `month` by kind; `None` when the month has no report.
pub fn closing_of(
    ctx: &dyn PostingReads,
    org: &Id,
    month: Period,
) -> Result<Option<BTreeMap<Ref<ProductKind>, Exact>>> {
    let Some(doc) = of_month(ctx, org, month, None)?.pop() else {
        return Ok(None);
    };
    let rows = doc.table(ReportTables::F.turnover)?;
    Ok(Some(
        rows.into_iter()
            .map(|row| (row.product_kind, row.closing))
            .collect(),
    ))
}

/// The notice that a filed report measured an item otherwise than its card `now` says: a bottle of
/// 0,7 l is another card than a bottle of 0,5 l. The report itself is compared, because the notice
/// is asked for when the card is already saved.
pub fn measure_changed(
    ctx: &dyn PostingReads,
    card: &CatalogItem,
    now: &<ExciseOfItem as FieldSet>::Draft,
) -> Result<Option<Notice>> {
    // The last filed report of a month holds its numbers.
    let mut filed = BTreeMap::new();
    for doc in posted(ctx, None)? {
        if is_submitted(&doc)?
            && let Some(month) = month_of(&doc)?
        {
            filed.insert((month, doc.org), doc);
        }
    }

    let item = Ref::<Item>::new(card.id);
    let mut months = Vec::new();
    for ((month, _), doc) in &filed {
        let rows = doc.table(ReportTables::F.items)?;
        for row in rows.iter().filter(|row| row.item == item) {
            let Some(kind) = row.product_kind else {
                continue;
            };
            let unit = ctx
                .catalog_item(&kind.id())?
                .data::<ProductKindData>()?
                .unit;
            if now.excise_kind != Some(kind) || content(now, unit) != row.unit_content {
                months.push(*month);
            }
        }
    }
    months.dedup();
    if months.is_empty() {
        return Ok(None);
    }
    let named: Vec<String> = months.iter().map(|m| m.label_ua()).collect();
    Ok(Some(
        Notice::new(
            ExciseNotice::MeasureOfFiledReportChanged,
            format!(
                "Цей товар уже є в поданих звітах № 1-ОП: {}. Після зміни виду, місткості чи кількості штук ці звіти треба уточнити. Якщо це інша пляшка чи пачка — створіть нову картку",
                named.join(", ")
            ),
        )
        .at(format!("data.{}", ExciseOfItem::F.excise_kind.name())),
    ))
}
