//! «Відомість МШП в експлуатації» (`inventory.low_value_statement`): how many low-value items each
//! responsible person has in use and where, on a date (НП(С)БО 9 п. 23). The inventory of these
//! items compares what a person really has with this statement (Положення № 879 розд. III п. 4.1
//! абз. 2), so its print form has blank columns for the actual quantity.

/// Print form of the report.
pub mod print {
    pub mod low_value_statement_form;
}

use module_sdk_ledger::core_catalogs::{Division, Item, ItemData};
use module_sdk_ledger::kinds::{Employee, Organization};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    FieldSet, Ref, ReportParams, ReportRow as TypedReportRow, ReportRowValues, TypedRow,
};

use super::low_value_card::{LOW_VALUE_CARD, card_params};
use crate::documents::low_value::low_value_item;
use crate::print::common::cell;
use crate::registers::LowValueRecord;

/// Code of the report.
pub const LOW_VALUE_STATEMENT: &str = "inventory.low_value_statement";

pub(super) const TITLE: &str = "Відомість МШП в експлуатації";

/// The parameters of the statement.
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct LowValueStatementParams {
    #[field(label = "Організація")]
    pub org: Ref<Organization>,
    #[field(label = "На дату")]
    pub date: Date,
    /// Whoever the items are recorded for, a dismissed employee too: the report shows what they
    /// still have.
    #[field(label = "Відповідальна особа")]
    pub responsible: Option<Ref<Employee>>,
    #[field(label = "Місце експлуатації")]
    pub division: Option<Ref<Division>>,
    #[field(label = "Номенклатура", meta = low_value_item)]
    pub item: Option<Ref<Item>>,
}

/// A row: what a person has of an item in a place.
#[derive(TypedReportRow)]
pub(super) struct StatementLine {
    #[column(label = "Відповідальна особа")]
    pub name: String,
    #[column(label = "Місце експлуатації")]
    pub division: String,
    #[column(label = "Номенклатура")]
    pub item: String,
    #[column(label = "Од.")]
    pub unit: String,
    #[column(label = "Кількість")]
    pub qty: Qty,
}

/// The items in use of the parameters, by the names of the person, the place and the item.
pub(super) fn records(
    ctx: &ReadCtx<'_>,
    p: &LowValueStatementParams,
) -> Result<Vec<LowValueRecord>> {
    let f = LowValueRecord::F;
    let filter = DimFilter::new()
        .dim_opt(f.responsible, p.responsible.as_ref())
        .dim_opt(f.division, p.division.as_ref())
        .dim_opt(f.item, p.item.as_ref());
    let names = ctx.names();
    let mut rows =
        ctx.balance_of::<LowValueRecord>(&p.org.id(), MomentBound::end_of_day(p.date), &filter)?;
    rows.retain(|r| !r.qty.is_zero());
    // The items without a place come first.
    let key = |id: Option<Id>| id.map(|i| names.sort_key(&i.to_string()));
    rows.sort_by_cached_key(|r| {
        (
            key(r.responsible.map(|x| x.id())),
            key(r.division.map(|x| x.id())),
            key(r.item.map(|x| x.id())),
        )
    });
    Ok(rows)
}

/// The unit of an item card.
pub(super) fn unit_name(ctx: &ReadCtx<'_>, item: Option<Ref<Item>>) -> Result<String> {
    let unit = match item {
        Some(i) => match ctx.catalog_item_opt(&i.id())? {
            Some(card) => card.data.read(ItemData::F.unit)?,
            None => None,
        },
        None => None,
    };
    match unit {
        Some(u) => ctx.repr(&u.id().to_string()),
        None => Ok(String::new()),
    }
}

/// «Відомість МШП в експлуатації».
pub struct LowValueStatement;

impl Report for LowValueStatement {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(LOW_VALUE_STATEMENT, TITLE).params(LowValueStatementParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p = LowValueStatementParams::from_params(params)?;
        let org = p.org.id();
        let names = ctx.names();
        let name = |id: Option<Id>| cell(id, |i| names.get(&i.to_string()));
        let mut result = ReportResult::new(
            TITLE,
            format!("на {}", module_sdk_ledger::kernel::format_date_ua(p.date)),
            StatementLine::columns(),
        );
        let from = Period::of(p.date).year_start().first_day();
        for r in records(ctx, &p)? {
            let line = StatementLine {
                name: name(r.responsible.map(|x| x.id())),
                division: name(r.division.map(|x| x.id())),
                item: name(r.item.map(|x| x.id())),
                unit: unit_name(ctx, r.item)?,
                qty: r.qty,
            };
            let mut row = ReportRow {
                cells: line.cells(),
                ..ReportRow::new(0)
            };
            if let Some(responsible) = r.responsible {
                row = row.drill(
                    StatementLine::F.qty.name(),
                    Drill::report(
                        LOW_VALUE_CARD,
                        card_params(&org, (from, p.date), responsible, r.division, r.item),
                    ),
                );
            }
            result.rows.push(row);
        }
        Ok(result)
    }
}
