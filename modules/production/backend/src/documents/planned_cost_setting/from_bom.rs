//! `production.plannedCost.calculate` proposes the planned materials cost of a product from its
//! specification. The «Заповнити за специфікацією» command of «Встановлення планової собівартості»
//! (`production.plannedCost.fill`, [`fill_from_bom`]) puts that proposal into the calculation; the
//! accountant enters the other articles.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::core_catalogs::ItemKind;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kinds::{ExpenseItem, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::{Ref, TypedRow};
use schemars::JsonSchema;
use serde::Serialize;

use super::{PlanRow, ROWS};
use crate::model::articles::{self, code};
use crate::model::catalogs::prod_bom;
use crate::model::plan::{planned, unit_cost_of};

/// A proposed line of a planned calculation.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlanProposal {
    #[schemars(with = "String")]
    pub item: Ref<Item>,
    #[schemars(with = "String")]
    pub article: Ref<ExpenseItem>,
    #[serde(rename = "article$")]
    pub article_name: String,
    /// Planned amount per unit of the product.
    #[schemars(with = "String")]
    pub amount: Price,
}

/// Result of `production.plannedCost.calculate`.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FromBom {
    #[schemars(with = "String")]
    pub item: Ref<Item>,
    #[schemars(with = "String")]
    pub bom: Id,
    #[serde(rename = "bom$")]
    pub bom_name: String,
    pub rows: Vec<PlanProposal>,
    /// The planned cost of one unit according to the proposal: Σ `amount` of `rows`, the sum that a
    /// «Встановлення планової собівартості» calculation with these rows gives
    /// ([`crate::model::plan::unit_cost_of`]).
    #[schemars(with = "String")]
    pub total: Price,
    /// Materials without a known cost on the date (no stock and no planned cost).
    pub missing: Vec<String>,
}

/// The planned materials cost of a product from its specification: the article `materials` (or the
/// article of the specification row; `semis_own` for semi-finished products) = Σ norm / qtyBase ×
/// the last unit cost of the material in stock on the date. A semi-finished product is valued at
/// its planned cost. The returnable waste of the specification at the price of its possible use
/// reduces the article `materials` (НП(С)БО 16 п. 12), the same article that the output credits for
/// the waste received. The accountant enters the other articles. `set_here` is the planned cost of
/// the semi-finished products that the form being filled sets itself: it takes effect with the
/// product's one, so it stands in for the cost set before.
pub fn planned_from_bom(
    ctx: &ReadCtx<'_>,
    org: &Id,
    item: Ref<Item>,
    date: Date,
    set_here: &BTreeMap<Ref<Item>, Price>,
) -> Result<FromBom> {
    let Some(spec) = prod_bom::spec_for(ctx, org, item, date)? else {
        // The param `item` of `production.plannedCost.calculate` (the product).
        return Err(Error::field(
            "item",
            format!(
                "Для «{}» немає специфікації на {}",
                ctx.repr(&item.to_string())?,
                module_sdk_ledger::kernel::format_date_ua(date)
            ),
        ));
    };
    let materials = Ref::new(articles::required_item(ctx, code::PRODUCTION_MATERIALS)?);
    let semis = Ref::new(articles::required_item(ctx, code::SEMIS_OWN)?);
    let mut by_article: Vec<(Ref<ExpenseItem>, Exact)> = Vec::new();
    let mut missing = Vec::new();
    let at = MomentBound::end_of_day(date);
    for m in &spec.materials {
        let it = ctx.catalog_item_opt(&m.item.id())?;
        let is_semi = it.as_ref().map(ItemKind::of).transpose()? == Some(ItemKind::Semi);
        let unit = if let Some(cost) = set_here.get(&m.item) {
            Some(Exact::from(*cost))
        } else if is_semi {
            planned(ctx, org, m.item, date)?.map(|p| Exact::from(p.unit_cost()))
        } else {
            None
        };
        let unit = match unit {
            Some(u) => Some(u),
            None => {
                let f = StockRecord::F;
                let r = ctx.balance_total(
                    StockRecord::CODE,
                    org,
                    at,
                    &DimFilter::new().dim(f.item, &m.item),
                )?;
                let q = r.qty(f.qty.name())?;
                if q.is_positive() {
                    Exact::from(r.amount(f.amount.name())?).checked_div(Exact::from(q))
                } else {
                    None
                }
            }
        };
        let Some(unit) = unit else {
            missing.push(ctx.repr(&m.item.to_string())?);
            continue;
        };
        let article = m
            .expense_item
            // saturate: an item without its own article goes to materials or semi-finished products
            .unwrap_or(if is_semi { semis } else { materials });
        add(&mut by_article, article, spec.per_unit(m.qty) * unit);
    }
    let waste = spec.waste_per_unit();
    if !waste.is_zero() {
        add(&mut by_article, materials, Exact::ZERO - waste);
    }
    let names = ctx.names();
    let rows: Vec<PlanProposal> = by_article
        .into_iter()
        .map(|(article, v)| PlanProposal {
            item,
            article,
            article_name: names.get(&article.to_string()),
            amount: v.to_price(),
        })
        .collect();
    Ok(FromBom {
        item,
        bom: spec.id,
        bom_name: spec.name,
        total: unit_cost_of(rows.iter().map(|r| r.amount)),
        rows,
        missing,
    })
}

/// Adds `value` to the amount of `article`.
fn add(by_article: &mut Vec<(Ref<ExpenseItem>, Exact)>, article: Ref<ExpenseItem>, value: Exact) {
    match by_article.iter_mut().find(|(a, _)| *a == article) {
        Some((_, v)) => *v += value,
        None => by_article.push((article, value)),
    }
}

/// «Заповнити за специфікацією» of «Встановлення планової собівартості» (the proposal from the
/// specification on the form, not only in the API). For the product `item`, or without it for every
/// product of the calculation, the proposal replaces the rows of the articles that the
/// specification gives ([`planned_from_bom`] on the document date: «Матеріали», own semi-finished
/// products, the articles of its rows); the rows of other articles stay. A semi-finished product of
/// the calculation goes before the products it is put into, and they take the cost it has here. A
/// material without a cost on the date is an error, not a smaller amount.
pub(crate) fn fill_from_bom(
    ctx: &ReadCtx<'_>,
    doc: &mut Document,
    item: Option<Ref<Item>>,
) -> Result<()> {
    let r = PlanRow::F;
    let products: Vec<Ref<Item>> = match item {
        Some(i) => vec![i],
        None => {
            let mut out: Vec<Ref<Item>> = Vec::new();
            for row in doc.rows(ROWS.name()) {
                if let Some(p) = row.read(r.product)?
                    && !out.contains(&p)
                {
                    out.push(p);
                }
            }
            out
        }
    };
    if products.is_empty() {
        return Err(Error::field(
            "item",
            "Вкажіть продукт: у калькуляції ще немає рядків",
        ));
    }
    for product in semis_first(ctx, doc, products)? {
        let set_here = costs_of_form(doc, product)?;
        let proposal = planned_from_bom(ctx, &doc.org, product, doc.date, &set_here)?;
        if !proposal.missing.is_empty() {
            return Err(Error::business(format!(
                "«{}»: немає собівартості матеріалів на {} — {}. Без неї стаття «Матеріали» була б меншою: оприбуткуйте матеріали або задайте напівфабрикатам планову собівартість",
                ctx.repr(&product.to_string())?,
                module_sdk_ledger::kernel::format_date_ua(doc.date),
                proposal.missing.join(", ")
            )));
        }
        let articles: BTreeSet<Ref<ExpenseItem>> =
            proposal.rows.iter().map(|x| x.article).collect();
        // Which rows the proposal replaces, and where the new rows go: after the other articles of
        // the product, else at the end (read before the rows change: a read can fail).
        let mut replaced = Vec::new();
        let mut after_product = None;
        let mut kept = 0;
        for row in doc.rows(ROWS.name()) {
            let of_product = row.read(r.product)? == Some(product);
            let gone = of_product
                && row
                    .read(r.expense_item)?
                    .is_some_and(|a| articles.contains(&a));
            replaced.push(gone);
            if !gone {
                kept += 1;
                if of_product {
                    after_product = Some(kept);
                }
            }
        }
        let rows = doc.rows_mut(ROWS.name());
        let mut replaced = replaced.into_iter();
        rows.retain(|_| replaced.next() != Some(true));
        let at = match after_product {
            Some(at) => at,
            None => rows.len(),
        };
        let new: Vec<Row> = proposal
            .rows
            .iter()
            .map(|x| {
                let mut row = Row::new();
                row.write(r.product, product);
                row.write(r.expense_item, x.article);
                row.write(r.amount, x.amount);
                row
            })
            .collect();
        rows.splice(at..at, new);
    }
    Ok(())
}

/// The products of the calculation in the order of filling: each after those that its
/// specification puts into it.
fn semis_first(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    products: Vec<Ref<Item>>,
) -> Result<Vec<Ref<Item>>> {
    let mut parts: BTreeMap<Ref<Item>, Vec<Ref<Item>>> = BTreeMap::new();
    for product in &products {
        let spec = prod_bom::spec_for(ctx, &doc.org, *product, doc.date)?;
        let materials = spec.into_iter().flat_map(|spec| spec.materials);
        let of_form = materials
            .map(|material| material.item)
            .filter(|item| products.contains(item));
        parts.insert(*product, of_form.collect());
    }

    let mut rest = products;
    let mut order: Vec<Ref<Item>> = Vec::with_capacity(rest.len());
    while !rest.is_empty() {
        let ready = rest.iter().position(|product| {
            let mut inside = parts.get(product).into_iter().flatten();
            inside.all(|part| order.contains(part))
        });
        let Some(ready) = ready else {
            // Specifications that go into each other: the check of the card refuses them.
            order.append(&mut rest);
            break;
        };
        order.push(rest.remove(ready));
    }
    Ok(order)
}

/// The planned unit cost of the products of the form, without `product` itself.
fn costs_of_form(doc: &Document, product: Ref<Item>) -> Result<BTreeMap<Ref<Item>, Price>> {
    let r = PlanRow::F;
    let mut amounts: BTreeMap<Ref<Item>, Vec<Price>> = BTreeMap::new();
    for row in doc.rows(ROWS.name()) {
        if let (Some(item), Some(amount)) = (row.read(r.product)?, row.read(r.amount)?)
            && item != product
        {
            amounts.entry(item).or_default().push(amount);
        }
    }
    Ok(amounts
        .into_iter()
        .map(|(item, amounts)| (item, unit_cost_of(amounts)))
        .collect())
}
