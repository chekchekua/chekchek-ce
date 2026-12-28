//! «Випуск продукції» (`production.output_report`): every output document of the period with the
//! quantity, the planned valuation, the actual cost after the closing (planned plus the corrections
//! of its batch) and the deviation. The actual cost is known only after the closing of the month,
//! so the output of a month not closed yet has a blank one, not the planned amount. The closing
//! corrects the cost of the works and services of a month as a whole, not by document, so theirs
//! stays blank here; the cost sheet shows it.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::ColumnKey;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::{FieldSet, RegisterRecord, ReportParams};

use super::percent;
use super::{
    DivisionProductFilter, RangeParams, closed_months, matches, name_of, org_range, read_params,
};
use crate::closing::step::LEVELS;
use crate::model::divisions;
use crate::registers::{OutputRecord, ReleaseKind};

pub const OUTPUT_REPORT: &str = "production.output_report";

static DOCUMENT: ColumnKey<String> = ColumnKey::flow("document");
static DATE: ColumnKey<NaiveDate> = ColumnKey::flow("date");
static DIVISION: ColumnKey<String> = ColumnKey::flow("division");
static PRODUCT: ColumnKey<String> = ColumnKey::flow("product");
static KIND: ColumnKey<String> = ColumnKey::flow("kind");
static QTY: ColumnKey<Qty> = ColumnKey::flow("qty");
static PLANNED: ColumnKey<Amount> = ColumnKey::flow("planned");
static ACTUAL: ColumnKey<Amount> = ColumnKey::flow("actual");
static DEVIATION: ColumnKey<Amount> = ColumnKey::flow("deviation");
static DEVIATION_PCT: ColumnKey<String> = ColumnKey::flow("deviationPct");

/// The parameters: the period, the division and the product.
#[derive(ReportParams, Debug, Clone, PartialEq)]
struct OutputParams {
    #[field(flatten)]
    range: RangeParams,
    #[field(flatten)]
    filter: DivisionProductFilter,
}

pub struct OutputReport;

impl Report for OutputReport {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(OUTPUT_REPORT, "Випуск продукції").params(OutputParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: OutputParams = read_params(params)?;
        let (org, from, to) = org_range(&p.range)?;
        let (division, product) = (p.filter.division, p.filter.product);
        let bounds = |register: &str| {
            MovementQuery::new(register, org)
                .after(MomentBound::start_of_day(from))
                .through(MomentBound::end_of_day(to))
        };
        // Batch corrections written by the closing: (batch document, product) → δ. A shift report
        // can output several products, and each of them has its own correction.
        let mut corrections: BTreeMap<(String, String), Amount> = BTreeMap::new();
        for code in LEVELS {
            for m in ctx.movements(&bounds(StockRecord::CODE).source(code))? {
                let s = StockRecord::from_reg_row(&m.row)?;
                if let (Some(b), Some(i)) = (s.batch, s.item) {
                    let delta = if m.sign < 0 { -s.amount } else { s.amount };
                    *corrections
                        .entry((b.id().to_string(), i.to_string()))
                        .or_default() += delta;
                }
            }
        }
        let mut movements: Vec<(StoredMovement, OutputRecord)> = Vec::new();
        for m in ctx.movements(&bounds(OutputRecord::CODE))? {
            let o = OutputRecord::from_reg_row(&m.row)?;
            if matches(&division, &o.division.map(|d| d.to_string()))
                && matches(&product, &o.item.map(|i| i.to_string()))
            {
                movements.push((m, o));
            }
        }
        let row_corrections = row_corrections(&movements, &corrections)?;
        let closed = closed_months(ctx, org, from, to)?;
        let names = ctx.names();
        let mut r = ReportResult::new(
            "Випуск продукції",
            subtitle(from, to, &movements, &closed),
            vec![
                DOCUMENT.column("Документ"),
                DATE.column("Дата"),
                DIVISION.column("Підрозділ"),
                PRODUCT.column("Продукт"),
                KIND.column("Вид випуску"),
                QTY.column("Кількість"),
                PLANNED.column("За плановою"),
                ACTUAL.column("Фактична"),
                DEVIATION.column("Відхилення"),
                DEVIATION_PCT.column("Відхилення, %"),
            ],
        );
        let mut tp = Amount::ZERO;
        // The total deviation, known when every row has one.
        let mut deviation = Some(Amount::ZERO);
        let mut qty_by_product: BTreeMap<String, Qty> = BTreeMap::new();
        for ((m, o), correction) in movements.iter().zip(row_corrections) {
            let d = o.division.map(|x| x.to_string());
            let item = o.item.map(|x| x.to_string());
            let qty = o.qty;
            let planned = o.planned_amount;
            let known =
                closed.contains(&Period::of(m.moment.date)) && o.kind != Some(ReleaseKind::Service);
            let correction = known.then_some(correction);
            let actual = correction.map(|correction| planned + correction);
            let share = correction.map(|correction| percent(correction, planned));
            let title = ctx
                .document_title(&m.recorder_id)?
                .unwrap_or_else(|| m.recorder_id.to_string());
            r.rows.push(
                ReportRow::new(0)
                    .put(&DOCUMENT, &title)
                    .put(&DATE, &m.moment.date)
                    .put(&DIVISION, &name_of(&names, &d, divisions::NO_DIVISION))
                    .put(&PRODUCT, &name_of(&names, &item, ""))
                    .put(&KIND, &kind_label(o.kind).to_string())
                    .put(&QTY, &qty)
                    .put(&PLANNED, &planned)
                    .put_opt(&ACTUAL, actual.as_ref())
                    .put_opt(&DEVIATION, correction.as_ref())
                    .put_opt(&DEVIATION_PCT, share.as_ref())
                    .drill(&DOCUMENT, Drill::document(m.recorder_id)),
            );
            tp += planned;
            deviation = deviation.zip(correction).map(|(sum, part)| sum + part);
            if let Some(i) = item {
                *qty_by_product.entry(i).or_default() += qty;
            }
        }
        r.totals.put(PLANNED.key(), tp);
        if let Some(deviation) = deviation {
            r.totals.put(ACTUAL.key(), tp + deviation);
            r.totals.put(DEVIATION.key(), deviation);
        }
        if qty_by_product.len() == 1 {
            r.totals
                .put(QTY.key(), qty_by_product.values().copied().sum::<Qty>());
        }
        Ok(r)
    }
}

fn kind_label(kind: Option<ReleaseKind>) -> &'static str {
    match kind {
        Some(ReleaseKind::Semi) => "напівфабрикат",
        Some(ReleaseKind::Service) => "роботи, послуги",
        Some(ReleaseKind::ByProduct) => "супутня продукція",
        Some(ReleaseKind::Product) | None => "готова продукція",
    }
}

/// The period, with the months whose output has no actual cost yet.
fn subtitle(
    from: NaiveDate,
    to: NaiveDate,
    movements: &[(StoredMovement, OutputRecord)],
    closed: &BTreeSet<Period>,
) -> String {
    let open: BTreeSet<Period> = movements
        .iter()
        .map(|(m, _)| Period::of(m.moment.date))
        .filter(|month| !closed.contains(month))
        .collect();
    let period = module_sdk_ledger::report::period_subtitle(from, to);
    if open.is_empty() {
        return period;
    }
    let months: Vec<String> = open.iter().map(|month| month.label_ua()).collect();
    format!(
        "{period} (місяць не закрито: {} — фактичну собівартість порахує закриття)",
        months.join(", ")
    )
}

/// The batch correction of every output row. Rows of products and semis get the correction of the
/// batch of their document and product. Several rows of one product in one document share it in
/// proportion to their quantities (the closing corrects the batch as a whole).
fn row_corrections(
    movements: &[(StoredMovement, OutputRecord)],
    corrections: &BTreeMap<(String, String), Amount>,
) -> Result<Vec<Amount>> {
    let mut out = vec![Amount::ZERO; movements.len()];
    let mut groups: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
    for (i, (m, o)) in movements.iter().enumerate() {
        // saturate: a blank release kind is a product (the field's default)
        if o.kind.unwrap_or(ReleaseKind::Product).is_stock()
            && let Some(item) = o.item
        {
            groups
                .entry((m.recorder_id.to_string(), item.to_string()))
                .or_default()
                .push(i);
        }
    }
    for (key, rows) in &groups {
        let Some(total) = corrections.get(key).copied().filter(|a| !a.is_zero()) else {
            continue;
        };
        let weights: Vec<Exact> = rows
            .iter()
            .filter_map(|&i| movements.get(i))
            .map(|(_, o)| Exact::from(o.qty))
            .collect();
        match crate::domain::calc::shares(total, &weights)? {
            Some(parts) => {
                for (&i, part) in rows.iter().zip(parts) {
                    if let Some(slot) = out.get_mut(i) {
                        *slot = part;
                    }
                }
            }
            None => {
                if let Some(slot) = rows.first().and_then(|&i| out.get_mut(i)) {
                    *slot = total;
                }
            }
        }
    }
    Ok(out)
}
