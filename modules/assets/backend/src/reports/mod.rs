//! Reports of the module, with drill-down to the account cards and the documents: one report
//! per file; a report with a print form is a folder with `print/` (the card of an asset and its
//! inventory card ОЗ-6 / НА-2).
//!
//! * [`assets.list`] — «Відомість необоротних активів» on a date;
//! * [`assets.depreciation_sheet`] — «Відомість нарахування амортизації» for a period;
//! * [`assets.card`] — «Картка необоротного активу» (the history of one asset);
//! * [`assets.movement`] — «Рух необоротних активів», sections I–II of form № 5.

pub mod asset_card;
pub mod asset_list;
pub mod asset_movement;
pub mod depreciation_sheet;

use std::collections::BTreeMap;

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::std_params;
use module_sdk_ledger::typed::{Ref, ReportParams};
use serde::Serialize;

/// The organization and period of a report of the module: the core's structure for the parameters
/// of `module_sdk_ledger::report::period_params` (used with `#[field(flatten)]` in the parameters
/// of a report).
pub use module_sdk_ledger::report::PeriodParams;

/// The parameters of a call of a report: an object (or none), read as the structure `P`.
pub(crate) fn read_params<P: ReportParams>(params: &Value) -> Result<P> {
    P::read(&module_sdk_ledger::report::params_object(params)?)
}

/// Registers the reports in the order of `meta.reports`, then the print form of the card.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.report(asset_list::AssetList);
    m.report(depreciation_sheet::DepreciationSheet);
    m.report(asset_card::AssetCardReport);
    m.report(asset_movement::AssetMovementReport)
        .place(crate::model::SECTION, 40);
    asset_card::register_print_forms(m);
}

/// The parameters of the drill to «Картка рахунку» (the report of the core): the account and the
/// asset as its first subconto.
#[derive(Serialize)]
struct AccountCardParams<'a> {
    account: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    sub1: Option<Ref<FixedAsset>>,
}

/// The period of a report whose cells lead to other reports.
#[derive(Clone, Copy)]
pub(crate) struct DrillPeriod {
    pub org: Id,
    pub from: Date,
    pub to: Date,
}

impl DrillPeriod {
    /// The drill to the report `code` for the period, with the `extra` parameters.
    pub(crate) fn report(&self, code: &str, extra: impl Serialize) -> Result<Drill> {
        let extra = serde_json::to_value(extra)?;
        Ok(Drill::report(
            code,
            std_params(&self.org, self.from, self.to, extra),
        ))
    }

    /// The drill to «Картка рахунку» of `account`, for one `asset` or for all.
    pub(crate) fn account_card(
        &self,
        account: &str,
        asset: Option<Ref<FixedAsset>>,
    ) -> Result<Drill> {
        self.report(
            "account_card",
            AccountCardParams {
                account,
                sub1: asset,
            },
        )
    }
}

pub(crate) fn year_start(d: Date) -> Date {
    dates::first_day_of_year(d)
}

pub(crate) fn account_label(ctx: &ReadCtx<'_>, code: &str) -> Result<String> {
    Ok(match ctx.account(code)? {
        Some(a) => format!("{} {}", a.code, a.name),
        None => code.to_string(),
    })
}

/// Adds the amounts of a row to the totals by the name of the column.
pub(crate) fn add_all(
    totals: &mut BTreeMap<&'static str, Amount>,
    row: &BTreeMap<&'static str, Amount>,
) {
    for (column, amount) in row {
        *totals.entry(column).or_default() += *amount;
    }
}

pub(crate) fn put_amounts(
    mut row: ReportRow,
    values: &BTreeMap<&'static str, Amount>,
) -> ReportRow {
    for (k, v) in values {
        row = row.amount(k, *v);
    }
    row
}
