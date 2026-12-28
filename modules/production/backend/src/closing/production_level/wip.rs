//! The WIP of a product at the end of the month, valued by the method of the division from the count
//! of the WIP (МР 373 п. 578, 581–583).

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use super::actual_cost::{ByArticle, ProductCost};
use super::division::Division;
use crate::documents::wip_count::{Completion, ITEMS, MANUAL, WipLineDraft, planned_part};
use crate::domain::calc::{Sub, shares};
use crate::model::articles::{Attrs, CostArticle};
use crate::model::divisions::WipMethod;
use crate::model::plan::{Plan, planned};
use crate::rules::notices::ProductionNotice;

impl Division<'_> {
    /// The WIP of a product by the count of the month: nothing when the division values none, or
    /// when there is no count (`count_missing`).
    pub(super) fn counted_wip(
        &self,
        ctx: &ReadCtx<'_>,
        attrs: &mut Attrs<'_, '_>,
        cost: &ProductCost,
        count_missing: &mut bool,
        out: &mut StepOutcome,
    ) -> Result<ByArticle> {
        let mut wip = ByArticle::new();
        if self.s.wip_method == WipMethod::None {
            return Ok(wip);
        }
        let Some(count) = self.data.wip_counts.get(self.d) else {
            *count_missing = true;
            return Ok(wip);
        };

        // The product may be in progress at several stages: one row per stage, the WIP is their sum.
        let of_product = |row: &WipLineDraft| {
            row.product.map(|item| item.to_string()).as_deref() == Some(cost.id.as_str())
        };
        let rows = count.doc.table_draft(ITEMS).strict()?;
        for row in rows.iter().filter(|row| of_product(row)) {
            // The manual valuation is one table per product, read once.
            if self.s.wip_method == WipMethod::Manual {
                return manual_wip(&count.doc, cost);
            }
            for (article, amount) in self.wip_of_row(ctx, attrs, cost, &count.doc, row, out)? {
                *wip.entry(article).or_default() += amount;
            }
        }
        Ok(wip)
    }

    /// The WIP of one row of the count, by the materials put into it or by the planned cost.
    fn wip_of_row(
        &self,
        ctx: &ReadCtx<'_>,
        attrs: &mut Attrs<'_, '_>,
        cost: &ProductCost,
        count: &Document,
        row: &WipLineDraft,
        out: &mut StepOutcome,
    ) -> Result<ByArticle> {
        let product = Id::parse(&cost.id).map_err(|e| Error::internal(e.to_string()))?;
        let plan = planned(ctx, &self.data.org, Ref::new(product), count.date)?;
        if self.s.wip_method == WipMethod::Materials
            && let Some(materials) = row.materials_amount.filter(|amount| amount.is_positive())
        {
            return wip_of_materials(attrs, cost, materials, plan.as_ref());
        }

        // saturate: a blank quantity in a posted count means nothing is in progress
        let qty = row.qty.unwrap_or(Qty::ZERO);
        let mut wip = ByArticle::new();
        let Some(plan) = plan else {
            if !qty.is_zero() {
                out.diagnostics.push(Diagnostic::from(Notice::new(
                    ProductionNotice::WipPlanMissing,
                    format!(
                        "{}: НЗВ «{}» не оцінено — немає планової собівартості на дату інвентаризації",
                        self.name(),
                        cost.name
                    ),
                )));
            }
            return Ok(wip);
        };
        let completion = Completion::of_row(row.completion).share();
        for line in &plan.lines {
            let article = line.article.to_string();
            let kind = attrs.of(Some(&article))?.cost_article;
            let value = planned_part(self.s.wip_method, kind, line.amount, qty, completion);
            if !value.is_zero() {
                *wip.entry(Some(article)).or_default() += value;
            }
        }
        Ok(wip)
    }
}

/// The WIP that the accountant valued by hand.
fn manual_wip(count: &Document, cost: &ProductCost) -> Result<ByArticle> {
    let mut wip = ByArticle::new();
    for row in count.table_draft(MANUAL).strict()? {
        if row.product.map(|item| item.to_string()).as_deref() == Some(cost.id.as_str())
            && let Some(article) = row.expense_item
        {
            *wip.entry(Some(article.to_string())).or_default() +=
                // saturate: a blank amount in a manual row of a posted count means zero
                row.amount.unwrap_or(Amount::ZERO);
        }
    }
    Ok(wip)
}

/// The WIP valued by its materials (МР 373 п. 578): their amount goes to the material articles of
/// the product in proportion to their costs.
fn wip_of_materials(
    attrs: &mut Attrs<'_, '_>,
    cost: &ProductCost,
    amount: Amount,
    plan: Option<&Plan>,
) -> Result<ByArticle> {
    let mut articles: Vec<Sub> = Vec::new();
    let mut weights: Vec<Exact> = Vec::new();
    for (article, costs) in &cost.pool {
        if attrs.of(article.as_deref())?.cost_article == CostArticle::Materials {
            articles.push(article.clone());
            weights.push(costs.exact().max_of(Exact::ZERO));
        }
    }
    if let Some(parts) = shares(amount, &weights)? {
        return Ok(articles.into_iter().zip(parts).collect());
    }

    // Without costs of materials the amount takes one article: the product's own, else the plan's.
    let mut article = articles.into_iter().next();
    if article.is_none() {
        for line in plan.iter().flat_map(|plan| &plan.lines) {
            let planned = line.article.to_string();
            if attrs.of(Some(&planned))?.cost_article == CostArticle::Materials {
                article = Some(Some(planned));
                break;
            }
        }
    }
    Ok(article
        .map(|article| (article, amount))
        .into_iter()
        .collect())
}
