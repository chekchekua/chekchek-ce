//! The materials inside the WIP of a division: the raw materials, the purchased components and the
//! own semi-finished products. A valuation by the planned calculation takes them at the planned
//! price, while the requisitions of the month wrote them off at the actual one, so the difference
//! stays in the cost of the output. One notice of the division names the amount; the step changes
//! none.
//!
//! The actual price needs the quantity of a material in a unit of the product, so a product without
//! a specification, or one whose material was not issued into it in the month, is not compared: the
//! notice of the other products names it.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::kernel::{Exact, Percent, Rounding};
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::{Ref, RegisterRecord};

use super::actual_cost::{ByArticle, ProductCost};
use super::division::Division;
use crate::closing::money;
use crate::documents::common::default_expense_item;
use crate::documents::wip_count::{ITEMS, WipLineDraft};
use crate::domain::calc::Sub;
use crate::model::articles::{self, Attrs, CostArticle, code};
use crate::model::catalogs::prod_bom::{Spec, spec_for};
use crate::model::divisions::WipMethod;
use crate::model::plan::{planned, unit_cost_of};
use crate::registers::IssueRecord;
use crate::rules::notices::ProductionNotice;
use module_sdk_ledger::acc;

/// The material articles of the WIP of a division at the planned and at the actual price.
#[derive(Default)]
pub(super) struct MaterialsAtPlan {
    articles: BTreeMap<Sub, ArticleGap>,
    /// Whether an article of some product differs by more than the rounding of its planned cost.
    differs: bool,
    /// The products whose actual price is not known.
    unknown: BTreeSet<String>,
}

#[derive(Default)]
struct ArticleGap {
    at_plan: Amount,
    at_actual: Amount,
    /// The names of the materials.
    items: BTreeSet<String>,
}

/// The materials of a specification for the units in progress, at the price of the requisitions.
type AtActual = BTreeMap<Sub, (Amount, BTreeSet<String>)>;

fn product_id(cost: &ProductCost) -> Result<Id> {
    Id::parse(&cost.id).map_err(|e| Error::internal(e.to_string()))
}

/// What the rounding of the planned cost of a unit (`per_unit`) can make of `at_plan`, the cost of
/// `units`: half of the last digit the plan was entered with, a kopeck or a ten-thousandth, for
/// every unit. For a cheap product half a kopeck is a real difference in the price, so the rounding
/// is no more than a hundredth of the amount. The two amounts are rounded to a kopeck themselves.
fn rounding_of_plan(per_unit: Price, units: Qty, at_plan: Amount) -> Amount {
    let kopeck = Amount::from_scaled(1);
    let entered = Exact::from(per_unit);
    let digit = if entered.round(Rounding::Kopeck).exact() == entered {
        kopeck.exact()
    } else {
        Exact::from(Price::from_scaled(1))
    };
    // not-a-norm: algorithm: half of a digit
    let of_units = digit * Exact::from(units) * Percent::from_int(50);
    // not-a-norm: algorithm: the part of the amount that still counts as rounding
    let small = at_plan.abs().exact() * Percent::from_int(1);
    of_units.min_of(small).round(Rounding::Kopeck) + kopeck
}

impl Division<'_> {
    /// Adds the material articles that the WIP of a product took from the planned calculation.
    pub(super) fn add_materials_at_plan(
        &mut self,
        ctx: &ReadCtx<'_>,
        attrs: &mut Attrs<'_, '_>,
        cost: &ProductCost,
    ) -> Result<()> {
        let mut kept = ByArticle::new();
        for (article, wip) in &cost.wip {
            let kind = attrs.of(article.as_deref())?.cost_article;
            if !wip.is_zero() && self.takes_whole(kind) {
                kept.insert(article.clone(), *wip);
            }
        }
        if kept.is_empty() {
            return Ok(());
        }
        let Some((units, date)) = self.units_by_plan(cost)? else {
            return Ok(());
        };

        let Some(actual) = self.materials_at_actual(ctx, attrs, cost, units, date)? else {
            self.at_plan.unknown.insert(cost.name.clone());
            return Ok(());
        };
        let mut compared: BTreeMap<Sub, ArticleGap> = BTreeMap::new();
        for (article, wip) in kept {
            compared.entry(article).or_default().at_plan = wip;
        }
        for (article, (amount, items)) in actual {
            // The WIP never exceeds the costs of its article.
            let amount = match cost.pool.get(&article) {
                Some(costs) => amount.min_of(*costs),
                None => amount,
            };
            let gap = compared.entry(article).or_default();
            gap.at_actual = amount;
            gap.items = items;
        }

        let product: Ref<Item> = Ref::new(product_id(cost)?);
        let plan = planned(ctx, &self.data.org, product, date)?;
        for (article, gap) in compared {
            let lines = plan.iter().flat_map(|plan| &plan.lines);
            let of_article = lines.filter(|line| Some(line.article.to_string()) == article);
            let per_unit = unit_cost_of(of_article.map(|line| line.amount));
            let rounding = rounding_of_plan(per_unit, units, gap.at_plan);
            self.at_plan.differs |= (gap.at_actual - gap.at_plan).abs() > rounding;
            let total = self.at_plan.articles.entry(article).or_default();
            total.at_plan += gap.at_plan;
            total.at_actual += gap.at_actual;
            total.items.extend(gap.items);
        }
        Ok(())
    }

    /// Whether the valuation by the plan takes the article as a material, in full.
    fn takes_whole(&self, article: CostArticle) -> bool {
        match self.s.wip_method {
            WipMethod::PlannedCost | WipMethod::DirectPlanned => article.is_material(),
            WipMethod::Materials => article == CostArticle::Materials,
            WipMethod::None | WipMethod::Manual => false,
        }
    }

    /// The units of the product that the count left in progress, with its date; `None` when the
    /// accountant stated the amount of their materials, or the works in progress have their own
    /// costs.
    fn units_by_plan(&self, cost: &ProductCost) -> Result<Option<(Qty, Date)>> {
        let Some(count) = self.data.wip_counts.get(self.d) else {
            return Ok(None);
        };
        let rows: Vec<WipLineDraft> = (count.doc.table_draft(ITEMS).strict()?)
            .into_iter()
            .filter(|row| row.product.map(|item| item.to_string()) == cost.sub())
            .collect();
        let stated = self.s.wip_method == WipMethod::Materials
            && (rows.iter()).any(|row| row.materials_amount.is_some_and(|a| a.is_positive()));
        if stated || cost.has_undelivered() {
            return Ok(None);
        }
        let units: Qty = rows.iter().filter_map(|row| row.qty).sum();
        Ok(units.is_positive().then_some((units, count.doc.date)))
    }

    /// The materials that the specification of the product norms for `units`, by article, at the
    /// price of the month's requisitions into it, less the returnable waste of the specification.
    fn materials_at_actual(
        &self,
        ctx: &ReadCtx<'_>,
        attrs: &mut Attrs<'_, '_>,
        cost: &ProductCost,
        units: Qty,
        date: Date,
    ) -> Result<Option<AtActual>> {
        let org = &self.data.org;
        let product: Ref<Item> = Ref::new(product_id(cost)?);
        let Some(spec) = spec_for(ctx, org, product, date)? else {
            return Ok(None);
        };
        let prices = self.issue_prices(ctx, cost, &spec)?;

        let mut out: BTreeMap<Sub, (Exact, BTreeSet<String>)> = BTreeMap::new();
        for material in &spec.materials {
            let card = ctx.catalog_item(&material.item.id())?;
            let account = acc::PRODUCTION.code();
            let article = default_expense_item(ctx, org, date, account, &card, Some(product))?
                .map(|article| article.to_string());
            if !self.takes_whole(attrs.of(article.as_deref())?.cost_article) {
                continue;
            }
            let Some(price) = prices.get(&material.item) else {
                return Ok(None);
            };
            let (amount, items) = out.entry(article).or_default();
            *amount += spec.per_unit(material.qty) * Exact::from(units) * *price;
            items.insert(card.name.clone());
        }

        // The planned calculation takes the returnable waste off the same article (НП(С)БО 16 п. 12).
        let article = articles::required_item(ctx, code::PRODUCTION_MATERIALS)?.to_string();
        let waste = spec.waste_per_unit() * Exact::from(units);
        if !waste.is_zero() {
            let (amount, _) = out.entry(Some(article)).or_default();
            *amount -= waste;
        }
        let rounded = out
            .into_iter()
            .map(|(article, (amount, items))| (article, (amount.round(Rounding::Kopeck), items)));
        Ok(Some(rounded.collect()))
    }

    /// The actual price of a unit of every material of the specification that the month's
    /// requisitions issued into the product.
    fn issue_prices(
        &self,
        ctx: &ReadCtx<'_>,
        cost: &ProductCost,
        spec: &Spec,
    ) -> Result<BTreeMap<Ref<Item>, Exact>> {
        let period = self.data.period;
        let mut documents: BTreeMap<Id, BTreeSet<Ref<Item>>> = BTreeMap::new();
        for movement in ctx.movements(
            &MovementQuery::new(IssueRecord::CODE, self.data.org)
                .after(MomentBound::start_of_day(period.first_day()))
                .through(MomentBound::end_of_day(period.last_day())),
        )? {
            let issue = IssueRecord::from_reg_row(&movement.row)?;
            let division = self.data.division(&issue.division.map(|d| d.to_string()));
            let product = issue.product.map(|p| p.to_string());
            if let Some(item) = issue.item
                && movement.sign > 0
                && division == *self.d
                && product == cost.sub()
                && spec.materials.iter().any(|m| m.item == item)
            {
                let items = documents.entry(movement.recorder_id).or_default();
                items.insert(item);
            }
        }

        let mut issued: BTreeMap<Ref<Item>, (Qty, Amount)> = BTreeMap::new();
        for (document, items) in documents {
            for movement in ctx.recorder_movements(&document)? {
                if movement.register != StockRecord::CODE {
                    continue;
                }
                let stock = StockRecord::from_reg_row(&movement.row)?;
                let Some(item) = stock.item.filter(|item| items.contains(item)) else {
                    continue;
                };
                let (qty, amount) = issued.entry(item).or_default();
                if movement.sign < 0 {
                    *qty += stock.qty;
                    *amount += stock.amount;
                } else {
                    *qty -= stock.qty;
                    *amount -= stock.amount;
                }
            }
        }
        Ok(issued
            .into_iter()
            .filter(|(_, (qty, _))| qty.is_positive())
            .filter_map(|(item, (qty, amount))| {
                let price = Exact::from(amount).checked_div(Exact::from(qty))?;
                Some((item, price))
            })
            .collect())
    }

    /// The notice of the division, when the two valuations differ.
    pub(super) fn materials_at_plan_notice(&self, ctx: &ReadCtx<'_>, out: &mut StepOutcome) {
        let at_plan: Amount = self.at_plan.articles.values().map(|gap| gap.at_plan).sum();
        let at_actual: Amount = self
            .at_plan
            .articles
            .values()
            .map(|gap| gap.at_actual)
            .sum();
        if !self.at_plan.differs || at_plan == at_actual {
            return;
        }

        let mut details: Vec<String> = Vec::new();
        for (article, gap) in &self.at_plan.articles {
            let name = match article {
                Some(id) => ctx.names().get(id),
                None => "Без статті".to_string(),
            };
            let items: Vec<&str> = gap.items.iter().map(String::as_str).collect();
            details.push(format!(
                "«{name}» ({}): за планом {}, за фактичною ціною {}, різниця {}",
                items.join(", "),
                money(gap.at_plan),
                money(gap.at_actual),
                money(gap.at_actual - gap.at_plan)
            ));
        }
        if !self.at_plan.unknown.is_empty() {
            let products: Vec<&str> = self.at_plan.unknown.iter().map(String::as_str).collect();
            details.push(format!(
                "не порівняно, бо немає специфікації або відпуску її матеріалів у місяці: {}",
                products.join(", ")
            ));
        }

        let side = if at_actual > at_plan {
            "увійшла до собівартості випуску"
        } else {
            "зменшила собівартість випуску"
        };
        let notice = Notice::new(
            ProductionNotice::WipMaterialsAtPlan,
            format!(
                "{}: матеріали й напівфабрикати в НЗВ оцінено за плановою калькуляцією — {}, а за фактичною ціною відпуску в місяці це {}. Різниця {} {side}",
                self.name(),
                money(at_plan),
                money(at_actual),
                money((at_actual - at_plan).abs()),
            ),
        );
        let details = format!("За статтями: {}", details.join("; "));
        out.diagnostics
            .push(Diagnostic::from(notice.cause(details)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rounding that a planned cost entered as `per_unit` explains for `units` in progress.
    fn rounding(per_unit: &str, units: i64, at_plan: &str) -> String {
        let per_unit: Price = per_unit.parse().unwrap();
        rounding_of_plan(per_unit, Qty::from_int(units), at_plan.parse().unwrap()).to_string()
    }

    #[test]
    fn half_of_the_last_digit_of_the_plan_is_rounding() {
        // 10 × 0,005 = 0,05 and the kopeck of the amounts
        assert_eq!(rounding("56.67", 10, "566.70"), "0.06");
        // 1 000 × 0,00005 = 0,05
        assert_eq!(rounding("56.6667", 1000, "56666.70"), "0.06");
    }

    #[test]
    fn the_rounding_of_a_cheap_product_is_a_hundredth_of_the_amount() {
        // 100 000 × 0,005 = 500,00, but 5 000,00 × 1 % = 50,00
        assert_eq!(rounding("0.05", 100_000, "5000.00"), "50.01");
        // 100 000 × 0,00005 = 5,00
        assert_eq!(rounding("0.0525", 100_000, "5250.00"), "5.01");
    }
}
