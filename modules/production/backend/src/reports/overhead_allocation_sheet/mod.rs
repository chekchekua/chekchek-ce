//! «Відомість розподілу загальновиробничих витрат» (`production.overhead_allocation_sheet`, the
//! accounting note «Бухгалтерська довідка-розрахунок розподілу ЗВВ»): by division, the items of 91
//! with their behaviour, the allocated and the unallocated amounts, the shares of the products with
//! their bases, the actual and the normal capacity and the ratio k (НП(С)БО 16 п. 16). The numbers
//! are the ones the closing posted (the month's registers `production.overhead` and
//! `production.capacity`).

/// Print forms of the report.
pub mod print {
    pub mod overhead_note;
}

use std::collections::BTreeMap;

use module_sdk_ledger::Names;
use module_sdk_ledger::kernel::{Exact, Share};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::report::ColumnKey;
use module_sdk_ledger::typed::{FieldSet, RegisterRecord, ReportParams};

use super::{DivisionFilter, MonthParams, card, matches, name_of, read_params};
use crate::domain::calc::{Sub, sub_ref};
use crate::model::SECTION;
use crate::model::articles::Behavior;
use crate::model::divisions;
use crate::registers::{CapacityRecord, OverheadRecord, ServedShop};
use module_sdk_ledger::acc;

pub const OVERHEAD_SHEET: &str = "production.overhead_allocation_sheet";

pub(crate) static NAME: ColumnKey<String> = ColumnKey::flow("name");
pub(crate) static BEHAVIOR: ColumnKey<String> = ColumnKey::flow("behavior");
pub(crate) static AMOUNT: ColumnKey<Amount> = ColumnKey::flow("amount");
pub(crate) static BASE: ColumnKey<Amount> = ColumnKey::flow("base");
pub(crate) static ALLOCATED: ColumnKey<Amount> = ColumnKey::flow("allocated");
pub(crate) static UNALLOCATED: ColumnKey<Amount> = ColumnKey::flow("unallocated");
pub(crate) static CAPACITY: ColumnKey<String> = ColumnKey::flow("capacity");

/// The parameters: the month and the division.
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub(crate) struct OverheadSheetParams {
    #[field(flatten)]
    pub month: MonthParams,
    #[field(flatten)]
    pub filter: DivisionFilter,
}

/// The capacity ratio k shown in a division's text, in percent: `min(C_a, C_n) / C_n` (НП(С)БО 16
/// п. 16).
fn ratio_percent(actual: Amount, normal: Amount) -> Exact {
    let part = Exact::from(actual.min_of(normal));
    match Share::of(part, Exact::from(normal)) {
        Some(Ok(k)) => Exact::new(k.percent_value()),
        // A capacity out of 0…C_n (never written by the closing): the ratio as it is.
        Some(Err(_)) | None => {
            // saturate: a division without its normal capacity has no percent of it
            part.checked_div(Exact::from(normal)).unwrap_or(Exact::ZERO)
                * Exact::from(Qty::from_int(100))
        }
    }
}

pub struct OverheadSheet;

/// The part of an article that a product took.
struct ProductShare {
    product: String,
    /// The workshop that makes the product, when it is not the division of the overhead.
    workshop: Sub,
    allocated: Amount,
    base: Amount,
}

/// The sums of an article, a division or the sheet.
#[derive(Clone, Copy, Default)]
struct Sums {
    amount: Amount,
    allocated: Amount,
    unallocated: Amount,
}

impl Sums {
    fn add(&mut self, other: Sums) {
        self.amount += other.amount;
        self.allocated += other.allocated;
        self.unallocated += other.unallocated;
    }

    fn put(&self, row: ReportRow) -> ReportRow {
        row.put(&AMOUNT, &self.amount)
            .put(&ALLOCATED, &self.allocated)
            .put(&UNALLOCATED, &self.unallocated)
    }
}

#[derive(Default)]
struct ArticleLine {
    sums: Sums,
    shares: Vec<ProductShare>,
}

impl ArticleLine {
    /// Adds a part of a product. The closing of a served workshop corrects the parts of its
    /// products to the final base, so a product may have two movements.
    fn add(&mut self, share: ProductShare) {
        let same =
            |s: &&mut ProductShare| s.product == share.product && s.workshop == share.workshop;
        if let Some(part) = self.shares.iter_mut().find(same) {
            part.allocated += share.allocated;
            part.base += share.base;
        } else {
            self.shares.push(share);
        }
    }
}

/// An article with one behaviour; the lines of an article go by the behaviour code (`FIXED` before
/// `VARIABLE`).
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct ArticleKey {
    article: Sub,
    behavior: String,
}

/// The capacity of a division in the month.
struct Capacity {
    actual: Amount,
    normal: Amount,
}

impl Capacity {
    fn text(&self) -> String {
        if self.normal.is_zero() {
            return format!("{} / не задано", format::amount(self.actual));
        }
        let k = ratio_percent(self.actual, self.normal);
        format!(
            "{} / {} ({} %)",
            format::amount(self.actual),
            format::amount(self.normal),
            format::decimal(
                k.decimal()
                    .round_dp_with_strategy(2, module_sdk_ledger::kernel::ROUNDING),
                2,
                2
            )
        )
    }
}

/// The sheet of a month.
struct Sheet<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    org: Id,
    period: Period,
}

impl Sheet<'_, '_> {
    fn movements(&self, register: &str) -> Result<Vec<StoredMovement>> {
        self.ctx.movements(
            &MovementQuery::new(register, self.org)
                .after(MomentBound::start_of_day(self.period.first_day()))
                .through(MomentBound::end_of_day(self.period.last_day())),
        )
    }

    /// The lines of the divisions that the filter admits.
    fn lines(
        &self,
        filter: &DivisionFilter,
    ) -> Result<BTreeMap<Sub, BTreeMap<ArticleKey, ArticleLine>>> {
        let mut lines: BTreeMap<Sub, BTreeMap<ArticleKey, ArticleLine>> = BTreeMap::new();
        for movement in self.movements(OverheadRecord::CODE)? {
            let record = OverheadRecord::from_reg_row(&movement.row)?;
            let division = record.division.map(|x| x.to_string());
            if !matches(&filter.division, &division) {
                continue;
            }
            let key = ArticleKey {
                article: record.article.map(|x| x.to_string()),
                behavior: record
                    .behavior
                    .map(|behavior| behavior.code().to_string())
                    // saturate: a blank behaviour shows blank
                    .unwrap_or_default(),
            };
            let line = lines.entry(division).or_default().entry(key).or_default();
            match record.product {
                Some(product) => line.add(ProductShare {
                    product: product.to_string(),
                    workshop: movement
                        .attr::<ServedShop>()?
                        .map(|ServedShop(shop)| shop.to_string()),
                    allocated: record.allocated,
                    base: record.base,
                }),
                None => line.sums.add(Sums {
                    amount: record.amount,
                    allocated: record.allocated,
                    unallocated: record.unallocated,
                }),
            }
        }
        Ok(lines)
    }

    fn capacities(&self) -> Result<BTreeMap<Sub, Capacity>> {
        let mut capacities = BTreeMap::new();
        for movement in self.movements(CapacityRecord::CODE)? {
            let record = CapacityRecord::from_reg_row(&movement.row)?;
            capacities.insert(
                record.division.map(|x| x.to_string()),
                Capacity {
                    actual: record.actual,
                    normal: record.normal,
                },
            );
        }
        Ok(capacities)
    }

    fn article_row(
        &self,
        names: &Names<'_>,
        division: &Sub,
        key: &ArticleKey,
        line: &ArticleLine,
    ) -> Result<ReportRow> {
        // saturate: an unknown behaviour shows blank
        let behavior = Behavior::parse(&key.behavior).map_or("", |b| b.text());
        let row = ReportRow::new(1)
            .put(&NAME, &name_of(names, &key.article, "Без статті"))
            .put(&BEHAVIOR, &behavior.to_string());
        let mut row = line.sums.put(row).drill_cells(
            &[AMOUNT.key(), ALLOCATED.key(), UNALLOCATED.key()],
            &self.card(acc::OVERHEADS.code(), &[&key.article, division])?,
        );
        for share in &line.shares {
            let product = Some(share.product.clone());
            let mut name = names.get(&share.product);
            if let Some(workshop) = &share.workshop {
                name = format!("{name} ({})", names.get(workshop));
            }
            // The share is on 23 of the division that makes the product.
            let maker = if share.workshop.is_some() {
                &share.workshop
            } else {
                division
            };
            row = row.child(
                ReportRow::new(2)
                    .put(&NAME, &name)
                    .put(&BASE, &share.base)
                    .put(&ALLOCATED, &share.allocated)
                    .drill(
                        &ALLOCATED,
                        self.card(acc::PRODUCTION.code(), &[&None, maker, &product])?,
                    ),
            );
        }
        Ok(row)
    }

    fn card(&self, account: &str, subs: &[&Sub]) -> Result<Drill> {
        let (from, to) = (self.period.first_day(), self.period.last_day());
        card(&self.org, from, to, account, subs)
    }
}

impl Report for OverheadSheet {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(
            OVERHEAD_SHEET,
            "Відомість розподілу загальновиробничих витрат",
        )
        .params(OverheadSheetParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: OverheadSheetParams = read_params(params)?;
        let (org, period) = (p.month.org.id(), p.month.period);
        let sheet = Sheet { ctx, org, period };
        let lines = sheet.lines(&p.filter)?;
        let capacities = sheet.capacities()?;
        let names = ctx.names();
        let mut r = ReportResult::new(
            "Відомість розподілу загальновиробничих витрат",
            period.label_ua(),
            vec![
                NAME.column("Підрозділ / стаття ЗВВ / продукт"),
                BEHAVIOR.column("Поведінка"),
                AMOUNT.column("Сума ЗВВ"),
                BASE.column("База розподілу"),
                ALLOCATED.column("Розподілено"),
                UNALLOCATED.column("Не розподілено (на собівартість реалізації)"),
                CAPACITY.column("Потужність: фактична / нормальна (k)"),
            ],
        );
        let mut total = Sums::default();
        for (division, articles) in &lines {
            let settings = divisions::settings(ctx, &org, sub_ref(division)?, period.last_day())?;
            let base = settings.overhead_base.label().to_lowercase();
            let mut group = ReportRow::new(0)
                .style(RowStyle::Group)
                .put(&NAME, &name_of(&names, division, divisions::NO_DIVISION))
                .put(&BEHAVIOR, &format!("база: {base}"));
            if let Some(capacity) = capacities.get(division) {
                group = group.put(&CAPACITY, &capacity.text());
            }
            let mut sums = Sums::default();
            for (key, line) in articles {
                sums.add(line.sums);
                group = group.child(sheet.article_row(&names, division, key, line)?);
            }
            total.add(sums);
            r.rows.push(sums.put(group));
        }
        r.totals.put(AMOUNT.key(), total.amount);
        r.totals.put(ALLOCATED.key(), total.allocated);
        r.totals.put(UNALLOCATED.key(), total.unallocated);
        Ok(r)
    }
}

/// Registers the report and its print forms.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.report(OverheadSheet)
        .place(SECTION, 20)
        .print(print::overhead_note::OverheadNote);
}
