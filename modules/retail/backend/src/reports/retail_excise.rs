//! «Акцизний податок з роздрібного продажу» `retail.excise_calc`: the base and the tax of the
//! period by shop, group of goods (a row of додаток 5 to the excise return) and item, from the
//! register `retail.excise`. Its totals are the accrual on 641 of the excise and the source of the
//! return.

use std::collections::BTreeMap;

use module_sdk_ledger::catalog::uk_sort_key;
use module_sdk_ledger::kinds::Warehouse;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::{ColumnKey, period_subtitle};
use module_sdk_ledger::typed::{DocFields, FieldSet, Ref, ReportParams};

use super::{StorePeriodParams, Z_JOURNAL, store_params, stores_of};
use crate::model::excise::ExciseGroup;
use crate::registers::{RETAIL_EXCISE, RetailExciseRecord};

/// Code of «Акцизний податок з роздрібного продажу».
pub const RETAIL_EXCISE_REPORT: &str = "retail.excise_calc";

/// «Акцизний податок з роздрібного продажу».
pub struct RetailExciseReport;

const NAME: ColumnKey<String> = ColumnKey::flow("name");
const BASE: ColumnKey<Amount> = ColumnKey::flow("exciseBase");
const EXCISE: ColumnKey<Amount> = ColumnKey::flow("excise");

/// The report totals.
#[derive(DocFields, Debug, Clone, PartialEq)]
struct ExciseTotals {
    #[field(no_meta)]
    excise_base: Option<Amount>,
    #[field(no_meta)]
    excise: Option<Amount>,
}

#[derive(Debug, Default, Clone, Copy)]
struct Sums {
    base: Amount,
    excise: Amount,
}

impl Sums {
    fn add(&mut self, other: Sums) {
        self.base += other.base;
        self.excise += other.excise;
    }

    fn is_zero(self) -> bool {
        self.base.is_zero() && self.excise.is_zero()
    }

    fn row(self, level: u32, name: &String) -> ReportRow {
        ReportRow::new(level)
            .put(&NAME, name)
            .put(&BASE, &self.base)
            .put(&EXCISE, &self.excise)
    }
}

/// The items of the groups of a shop.
type Groups = BTreeMap<ExciseGroup, BTreeMap<Option<String>, Sums>>;

impl Report for RetailExciseReport {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(
            RETAIL_EXCISE_REPORT,
            "Акцизний податок з роздрібного продажу",
        )
        .params(StorePeriodParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p = StorePeriodParams::from_params(params)?;
        let org = p.period.org();
        let (from, to) = p.period.range()?;
        let mut r = ReportResult::new(
            "Акцизний податок з роздрібного продажу",
            period_subtitle(from, to),
            vec![
                NAME.column("Магазин / група / товар"),
                BASE.column("Вартість з ПДВ без акцизу"),
                EXCISE.column("Акцизний податок"),
            ],
        );

        let names = ctx.names();
        let mut total = Sums::default();
        for store in stores_of(ctx, &org, p.store)? {
            let mut of_store = Sums::default();
            let mut groups = Vec::new();
            for (group, items) in groups_of(ctx, &org, store.warehouse, from, to)? {
                let mut of_group = Sums::default();
                let mut rows: Vec<(String, Sums)> = items
                    .into_iter()
                    .filter(|(_, sums)| !sums.is_zero())
                    .map(|(item, sums)| {
                        let name = match item {
                            Some(item) => names.get(&item),
                            None => "Без номенклатури".into(),
                        };
                        (name, sums)
                    })
                    .collect();
                rows.sort_by_cached_key(|(name, _)| uk_sort_key(name));
                for (_, sums) in &rows {
                    of_group.add(*sums);
                }
                if rows.is_empty() {
                    continue;
                }
                let mut row = of_group.row(1, &group.label().to_string());
                for (name, sums) in &rows {
                    row = row.child(sums.row(2, name));
                }
                groups.push(row);
                of_store.add(of_group);
            }
            if groups.is_empty() {
                continue;
            }
            let mut row = of_store.row(0, &store.name).style(RowStyle::Group).drill(
                BASE.key(),
                Drill::report(Z_JOURNAL, store_params(&org, from, to, &store)),
            );
            for group in groups {
                row = row.child(group);
            }
            r.rows.push(row);
            total.add(of_store);
        }

        ExciseTotals {
            excise_base: Some(total.base),
            excise: Some(total.excise),
        }
        .write(&mut r.totals);
        Ok(r)
    }
}

/// The turnovers of a shop by group and item.
fn groups_of(
    ctx: &ReadCtx<'_>,
    org: &Id,
    warehouse: Ref<Warehouse>,
    from: Date,
    to: Date,
) -> Result<Groups> {
    let f = RetailExciseRecord::F;
    let rows = ctx.turnovers(
        RETAIL_EXCISE,
        org,
        from,
        to,
        &DimFilter::new().dim(f.warehouse, &warehouse),
        &[f.group.name(), f.item.name()],
        Periodicity::None,
    )?;
    let mut groups = Groups::new();
    for row in rows {
        let Some(group) = row.dim(f.group.name()).and_then(ExciseGroup::parse) else {
            continue;
        };
        let item = row.dim(f.item.name()).map(ToString::to_string);
        groups
            .entry(group)
            .or_default()
            .entry(item)
            .or_default()
            .add(Sums {
                base: row.net_amount(f.base.name())?,
                excise: row.net_amount(f.excise.name())?,
            });
    }
    Ok(groups)
}
