//! The warning of the final check about the production orders whose materials went into the cost of
//! another output. A division that values no work in progress («Не оцінювати») gives all the costs of
//! a product to the output of the month. When an order for the same product is not finished, its
//! materials are among them, so the stock of the finished products is overstated and the work in
//! progress understated (Інструкція № 291, рах. 23, 26; НП(С)БО 16 п. 11). The program cannot split
//! the costs itself: the costing is by the kind of product, and the order is only a plan.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::kernel::{Exact, Rounding, format_date_ua, format_qty_ua};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::RegisterRecord;

use super::money;
use crate::domain::calc::Sub;
use crate::model::divisions::WipMethod;
use crate::queries::month_data::MonthData;
use crate::registers::{CalcRecord, IssueRecord, OutputRecord, ReleaseKind};
use crate::reports::orders_progress::{OrderLine, order_lines};
use crate::rules::notices::ProductionNotice;

/// A product of a division.
type Product = (Sub, String);

/// An open order for a product that the month released, in a division that values no work in
/// progress.
struct Unfinished {
    order: OrderLine,
    product: Product,
    division_name: String,
    released: Qty,
}

/// Names the open orders whose materials are in the cost of the output of the month.
pub(super) fn unvalued_orders(
    read: &ReadCtx<'_>,
    data: &MonthData,
    out: &mut StepOutcome,
) -> Result<()> {
    let unfinished = unfinished(read, data)?;
    if unfinished.is_empty() {
        return Ok(());
    }

    let earlier = last_outputs(read, data)?;
    let requisitions = requisitions(read, data)?;
    let costs = costs_of_output(read, data)?;
    for u in &unfinished {
        let since = earlier.get(&u.product).copied();
        let Some(documents) = requisitions.get(&u.order.doc.id) else {
            continue;
        };
        let issued = materials(read, data, (since, documents), &u.product.1)?;
        // A product without a calculation has no cost to name.
        let Some(cost) = costs.get(&u.product).copied() else {
            continue;
        };
        if issued.is_positive() && cost.is_positive() {
            out.diagnostics.push(warning(read, data, u, issued, cost));
        }
    }
    Ok(())
}

fn unfinished(read: &ReadCtx<'_>, data: &MonthData) -> Result<Vec<Unfinished>> {
    let (from, to) = (data.period.first_day(), data.period.last_day());
    let mut out = Vec::new();
    for order in order_lines(read, &data.org, from, to)? {
        let Some(item) = order.header.product.map(|p| p.to_string()) else {
            continue;
        };
        let division = data.division(&order.header.division.map(|d| d.to_string()));
        let settings = data.settings(&division)?;
        if order.closed()
            || !order.remainder().is_positive()
            || settings.wip_method != WipMethod::None
        {
            continue;
        }

        let released: Qty = data
            .outputs_of(&division)
            .filter(|o| o.item == item && o.kind.is_stock())
            .map(|o| o.qty)
            .sum();
        if released.is_positive() {
            out.push(Unfinished {
                order,
                product: (division, item),
                division_name: settings.name,
                released,
            });
        }
    }
    Ok(out)
}

/// The last month before this one in which a product was released: the costs up to its end are in
/// the cost of that output.
fn last_outputs(read: &ReadCtx<'_>, data: &MonthData) -> Result<BTreeMap<Product, Period>> {
    let mut out: BTreeMap<Product, Period> = BTreeMap::new();
    for m in read.movements(
        &MovementQuery::new(OutputRecord::CODE, data.org)
            .through(MomentBound::end_of_day(data.period.prev().last_day())),
    )? {
        let record = OutputRecord::from_reg_row(&m.row)?;
        let Some(item) = record.item else { continue };
        if !record.kind.is_some_and(ReleaseKind::is_stock) {
            continue;
        }
        let product = (
            data.division(&record.division.map(|d| d.to_string())),
            item.to_string(),
        );
        let month = Period::of(m.moment.date);
        let last = out.entry(product).or_insert(month);
        *last = (*last).max(month);
    }
    Ok(out)
}

/// The documents that issued materials for an order, by the order.
fn requisitions(read: &ReadCtx<'_>, data: &MonthData) -> Result<BTreeMap<Id, BTreeSet<Id>>> {
    let mut out: BTreeMap<Id, BTreeSet<Id>> = BTreeMap::new();
    for m in read.movements(
        &MovementQuery::new(IssueRecord::CODE, data.org)
            .through(MomentBound::end_of_day(data.period.last_day())),
    )? {
        if let Some(order) = IssueRecord::from_reg_row(&m.row)?.order {
            out.entry(order.id()).or_default().insert(m.recorder_id);
        }
    }
    Ok(out)
}

/// What the `documents` of an order debited to 23 of the product after the month `since`.
fn materials(
    read: &ReadCtx<'_>,
    data: &MonthData,
    (since, documents): (Option<Period>, &BTreeSet<Id>),
    product: &str,
) -> Result<Amount> {
    let entries = read.gl_entries(&EntryQuery {
        org: Some(data.org),
        from: since.map(|month| month.next().first_day()),
        to: Some(data.period.last_day()),
        account: Some(acc::PRODUCTION.code().to_string()),
        ..Default::default()
    })?;
    Ok(entries
        .iter()
        .filter(|e| documents.contains(&e.recorder_id))
        .filter(|e| {
            acc::PRODUCTION.covers(&e.entry.dr) && e.entry.dr_sub[2].as_deref() == Some(product)
        })
        .map(|e| e.entry.amount)
        .sum())
}

/// The actual cost of the output of the month, by the calculation of the level steps.
fn costs_of_output(read: &ReadCtx<'_>, data: &MonthData) -> Result<BTreeMap<Product, Amount>> {
    let mut out: BTreeMap<Product, Amount> = BTreeMap::new();
    for m in read.movements(
        &MovementQuery::new(CalcRecord::CODE, data.org)
            .after(MomentBound::start_of_day(data.period.first_day()))
            .through(MomentBound::end_of_day(data.period.last_day())),
    )? {
        let record = CalcRecord::from_reg_row(&m.row)?;
        let Some(product) = record.product else {
            continue;
        };
        let division = data.division(&record.division.map(|d| d.to_string()));
        *out.entry((division, product.to_string())).or_default() += record.actual;
    }
    Ok(out)
}

fn warning(
    read: &ReadCtx<'_>,
    data: &MonthData,
    u: &Unfinished,
    issued: Amount,
    cost: Amount,
) -> Diagnostic {
    let product = read.names().get(&u.product.1);
    let done = if u.order.output.is_positive() {
        format!(
            "випущено {} з {}",
            format_qty_ua(u.order.output),
            format_qty_ua(u.order.plan())
        )
    } else {
        "не випущено жодної одиниці".to_string()
    };
    let per_unit = match Exact::from(cost).checked_div(Exact::new(u.released.decimal())) {
        Some(unit) => format!(", по {} за одиницю", money(unit.round(Rounding::Kopeck))),
        None => String::new(),
    };

    Diagnostic::from(Notice::new(
        ProductionNotice::OrderCostsInOutput,
        format!(
            "У підрозділі «{}» незавершене виробництво не оцінюється, а за виробничим замовленням {} («{product}», {}) видано матеріалів на {} і {done}. Ці витрати увійшли в собівартість випуску місяця: «{product}», {} — {}{per_unit}. Якщо замовлення ще в роботі, задайте підрозділу метод оцінки і внесіть «Інвентаризацію незавершеного виробництва» на {}",
            u.division_name,
            u.order.doc.number,
            format_qty_ua(u.order.plan()),
            money(issued),
            format_qty_ua(u.released),
            money(cost),
            format_date_ua(data.period.last_day()),
        ),
    ))
    .link(Link::Document {
        id: u.order.doc.id,
    })
}
