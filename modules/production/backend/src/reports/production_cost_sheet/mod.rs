//! «Калькуляція фактичної собівартості продукції» (`production.cost_sheet`): for every division and
//! product of a month, the cost articles with the WIP at the start, the costs of the month, the
//! reductions (defects, waste, by-products), the WIP at the end and the actual cost of the output.
//! The product line shows the quantity, the actual and the planned unit cost and the deviation
//! (НП(С)БО 9 п. 21: the normative cost is corrected to the actual one; МР 373 п. 305: the costing
//! articles).
//!
//! Everything comes from the ledger: `actual = planned credits + corrections of the closing`,
//! `reductions = credits − planned − corrections`, `WIP end = start + costs − credits`. Before the
//! month is closed, the actual cost equals the planned one. A product without a planned cost has
//! nothing to deviate from: its planned unit cost and deviation are blank, and the deviation of its
//! division leaves it out.
//!
//! The closing moves a division's direct costs without a product (wages of workers who work on
//! several products) to the products (Дт 23 «продукт» Кт 23 «без продукту», НП(С)БО 16 п. 11: a
//! direct cost that cannot be attributed directly is allocated on an allocation base). That
//! transfer has its own column «Розподілено на продукти» (`−` on the line without a product, `+` on
//! the products). It is neither a cost of the products nor a reduction of the line without a
//! product: a division's costs are the costs it bore, counted once.

/// Print forms of the report.
pub mod print {
    pub mod cost_calculation;
}

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::Names;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::ColumnKey;
use module_sdk_ledger::typed::{FieldSet, ReportParams};
use serde::Serialize;

use super::production_output_report::OUTPUT_REPORT;
use super::{
    DivisionProductFilter, MonthParams, card, closed_months, matches, name_of, percent, read_params,
};
use crate::domain::calc::Sub;
use crate::model::SECTION;
use crate::model::divisions::NO_DIVISION;
use crate::queries::month_data::{Key23, Ledger, MonthData};
use module_sdk_ledger::acc;

pub const COST_SHEET: &str = "production.cost_sheet";

pub(crate) static NAME: ColumnKey<String> = ColumnKey::flow("name");
pub(crate) static OPEN_WIP: ColumnKey<Amount> = ColumnKey::flow("openWip");
pub(crate) static COSTS: ColumnKey<Amount> = ColumnKey::flow("costs");
pub(crate) static ALLOCATED: ColumnKey<Amount> = ColumnKey::flow("allocated");
pub(crate) static REDUCTIONS: ColumnKey<Amount> = ColumnKey::flow("reductions");
pub(crate) static CLOSE_WIP: ColumnKey<Amount> = ColumnKey::flow("closeWip");
pub(crate) static ACTUAL: ColumnKey<Amount> = ColumnKey::flow("actual");
pub(crate) static QTY: ColumnKey<Qty> = ColumnKey::flow("qty");
pub(crate) static UNIT_COST: ColumnKey<Price> = ColumnKey::flow("unitCost");
pub(crate) static PLANNED_UNIT: ColumnKey<Price> = ColumnKey::flow("plannedUnit");
pub(crate) static DEVIATION: ColumnKey<Amount> = ColumnKey::flow("deviation");
pub(crate) static DEVIATION_PCT: ColumnKey<String> = ColumnKey::flow("deviationPct");

/// The parameters: the month, the division and the product.
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub(crate) struct CostSheetParams {
    #[field(flatten)]
    pub month: MonthParams,
    #[field(flatten)]
    pub filter: DivisionProductFilter,
}

/// The parameters of the drill-down to «Випуск продукції» for a division's product.
#[derive(Serialize)]
struct OutputDrill<'a> {
    org: &'a Id,
    from: Date,
    to: Date,
    division: &'a Sub,
    product: &'a str,
}

pub struct CostSheet;

#[derive(Default, Clone, Copy)]
struct Line {
    open: Amount,
    costs: Amount,
    allocated: Amount,
    reductions: Amount,
    close: Amount,
    actual: Amount,
    planned: Amount,
    /// The actual cost less the planned one; `None` for a product without a planned cost.
    deviation: Option<Amount>,
}

impl Line {
    fn add(&mut self, o: &Line) {
        self.open += o.open;
        self.costs += o.costs;
        self.allocated += o.allocated;
        self.reductions += o.reductions;
        self.close += o.close;
        self.actual += o.actual;
        self.planned += o.planned;
        self.deviation = match (self.deviation, o.deviation) {
            (Some(sum), Some(part)) => Some(sum + part),
            (known, None) | (None, known) => known,
        };
    }

    /// The line of a product or of its article, by whether the product has a planned cost.
    fn against_plan(mut self, planned: bool) -> Line {
        if !planned {
            self.deviation = None;
        }
        self
    }
}

/// The lines of the sheet: division → product → article.
type Tree = BTreeMap<Sub, BTreeMap<Sub, BTreeMap<Sub, Line>>>;

impl Line {
    /// The line of a position on 23.
    fn of(ledger: &Ledger, key: &Key23) -> Line {
        let at = |amounts: &BTreeMap<Key23, Amount>| {
            // saturate: a key without movements has a zero balance
            amounts.get(key).copied().unwrap_or(Amount::ZERO)
        };
        let of_documents: Amount = ledger
            .output_credits
            .get(key)
            .into_iter()
            .flat_map(BTreeMap::values)
            .copied()
            .sum();
        let to_consumers: Amount = ledger
            .aux_credits
            .get(key)
            .into_iter()
            .flat_map(BTreeMap::values)
            .copied()
            .sum();
        let planned = of_documents + to_consumers;
        let open = at(&ledger.open23);
        let allocated = at(&ledger.transfer23);
        let debit = at(&ledger.debit23);
        let credit = at(&ledger.credit23);
        let closing = at(&ledger.closing_credit23);
        // The allocation of step A is neither a cost of the product nor a reduction of the line
        // without a product.
        let (_, product, _) = key;
        let (costs, reductions, actual) = if product.is_none() {
            (debit, credit + allocated, Amount::ZERO)
        } else {
            (
                debit - allocated,
                credit - planned - closing,
                planned + closing,
            )
        };
        Line {
            open,
            costs,
            allocated,
            reductions,
            close: open + debit - credit,
            actual,
            planned,
            deviation: Some(actual - planned),
        }
    }
}

/// The lines of the ledger that the filter admits.
fn tree_of(ledger: &Ledger, filter: &DivisionProductFilter) -> Tree {
    let keys: BTreeSet<&Key23> = ledger
        .open23
        .keys()
        .chain(ledger.debit23.keys())
        .chain(ledger.credit23.keys())
        .collect();
    let mut tree = Tree::new();
    for key in keys {
        let (division, product, article) = key;
        if !matches(&filter.division, division) || !matches(&filter.product, product) {
            continue;
        }
        tree.entry(division.clone())
            .or_default()
            .entry(product.clone())
            .or_default()
            .insert(article.clone(), Line::of(ledger, key));
    }
    tree
}

/// The rows of the sheet.
struct Sheet<'a> {
    org: Id,
    period: Period,
    data: &'a MonthData,
    names: Names<'a>,
}

impl Sheet<'_> {
    fn article_row(
        &self,
        division: &Sub,
        product: &Sub,
        article: &Sub,
        line: &Line,
    ) -> Result<ReportRow> {
        Ok(ReportRow::new(2)
            .put(&NAME, &name_of(&self.names, article, "Без статті"))
            .put(&OPEN_WIP, &line.open)
            .put(&COSTS, &line.costs)
            .put(&ALLOCATED, &line.allocated)
            .put(&REDUCTIONS, &line.reductions)
            .put(&CLOSE_WIP, &line.close)
            .put(&ACTUAL, &line.actual)
            .put_opt(&DEVIATION, line.deviation.as_ref())
            .drill_cells(
                &[
                    OPEN_WIP.key(),
                    COSTS.key(),
                    ALLOCATED.key(),
                    REDUCTIONS.key(),
                    CLOSE_WIP.key(),
                    ACTUAL.key(),
                ],
                &self.card_23(&[article, division, product])?,
            ))
    }

    /// The row of a product with its `articles` and their `sum`.
    fn product_row(
        &self,
        division: &Sub,
        product: &Sub,
        articles: Vec<ReportRow>,
        sum: &Line,
    ) -> Result<ReportRow> {
        let title = name_of(
            &self.names,
            product,
            "Витрати без продукту (розподіляються на продукцію)",
        );
        let mut row = ReportRow::new(1).style(RowStyle::Group).put(&NAME, &title);
        for article in articles {
            row = row.child(article);
        }
        let qty = match product {
            Some(product) => self.data.output_qty(division, product),
            None => Qty::ZERO,
        };
        row = fill(row, sum, qty).drill_cells(
            &[OPEN_WIP.key(), COSTS.key(), CLOSE_WIP.key()],
            &self.card_23(&[&None, division, product])?,
        );
        if let Some(product) = product {
            let output = OutputDrill {
                org: &self.org,
                from: self.period.first_day(),
                to: self.period.last_day(),
                division,
                product,
            };
            row = row.drill(
                &QTY,
                Drill::report(OUTPUT_REPORT, serde_json::to_value(output)?),
            );
        }
        Ok(row)
    }

    fn card_23(&self, subs: &[&Sub]) -> Result<Drill> {
        card(
            &self.org,
            self.period.first_day(),
            self.period.last_day(),
            acc::PRODUCTION.code(),
            subs,
        )
    }
}

impl Report for CostSheet {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(COST_SHEET, "Калькуляція фактичної собівартості продукції")
            .params(CostSheetParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: CostSheetParams = read_params(params)?;
        let (org, period) = (p.month.org.id(), p.month.period);
        let data = MonthData::load(ctx, &org, period, &[])?;
        let tree = tree_of(&data.ledger, &p.filter);
        let closed = closed_months(ctx, org, period.first_day(), period.last_day())?;
        let subtitle = if closed.contains(&period) {
            period.label_ua()
        } else {
            format!(
                "{} (місяць не закрито: собівартість — за плановою оцінкою)",
                period.label_ua()
            )
        };
        let mut r = ReportResult::new(
            "Калькуляція фактичної собівартості продукції",
            subtitle,
            vec![
                NAME.column("Підрозділ / продукт / стаття калькуляції"),
                OPEN_WIP.column("НЗВ на початок"),
                COSTS.column("Витрати за місяць"),
                ALLOCATED.column("Розподілено на продукти"),
                REDUCTIONS.column("Зменшення (брак, відходи, супутня)"),
                CLOSE_WIP.column("НЗВ на кінець"),
                ACTUAL.column("Фактична собівартість випуску"),
                QTY.column("Кількість"),
                UNIT_COST.column("Собівартість одиниці"),
                PLANNED_UNIT.column("Планова одиниці"),
                DEVIATION.column("Відхилення, грн"),
                DEVIATION_PCT.column("Відхилення, %"),
            ],
        );
        let sheet = Sheet {
            org,
            period,
            data: &data,
            names: ctx.names(),
        };
        let mut grand = Line::default();
        for (division, products) in &tree {
            let title = name_of(&sheet.names, division, NO_DIVISION);
            let mut row = ReportRow::new(0).style(RowStyle::Group).put(&NAME, &title);
            let mut of_division = Line::default();
            for (product, articles) in products {
                let mut of_product = Line::default();
                for line in articles.values() {
                    of_product.add(line);
                }
                let has_plan = !of_product.planned.is_zero() || of_product.actual.is_zero();
                let of_product = of_product.against_plan(has_plan);
                let mut rows = Vec::new();
                for (article, line) in articles {
                    let line = line.against_plan(has_plan);
                    rows.push(sheet.article_row(division, product, article, &line)?);
                }
                row = row.child(sheet.product_row(division, product, rows, &of_product)?);
                of_division.add(&of_product);
            }
            grand.add(&of_division);
            r.rows.push(fill(row, &of_division, Qty::ZERO));
        }
        r.totals.put(OPEN_WIP.key(), grand.open);
        r.totals.put(COSTS.key(), grand.costs);
        r.totals.put(ALLOCATED.key(), grand.allocated);
        r.totals.put(REDUCTIONS.key(), grand.reductions);
        r.totals.put(CLOSE_WIP.key(), grand.close);
        r.totals.put(ACTUAL.key(), grand.actual);
        if let Some(deviation) = grand.deviation {
            r.totals.put(DEVIATION.key(), deviation);
        }
        Ok(r)
    }
}

fn fill(row: ReportRow, s: &Line, qty: Qty) -> ReportRow {
    let share = s.deviation.map(|deviation| percent(deviation, s.planned));
    let mut row = row
        .put(&OPEN_WIP, &s.open)
        .put(&COSTS, &s.costs)
        .put(&ALLOCATED, &s.allocated)
        .put(&REDUCTIONS, &s.reductions)
        .put(&CLOSE_WIP, &s.close)
        .put(&ACTUAL, &s.actual)
        .put_opt(&DEVIATION, s.deviation.as_ref())
        .put_opt(&DEVIATION_PCT, share.as_ref());
    if qty.is_positive() {
        row = row
            .put(&QTY, &qty)
            .put_opt(&UNIT_COST, s.actual.unit_price(qty).as_ref())
            .put_opt(
                &PLANNED_UNIT,
                s.deviation.and_then(|_| s.planned.unit_price(qty)).as_ref(),
            );
    }
    row
}

/// Registers the report and its print forms.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.report(CostSheet)
        .place(SECTION, 10)
        .print(print::cost_calculation::CostCalculation);
}
