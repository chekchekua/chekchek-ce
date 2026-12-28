//! The base of the VAT liabilities on the materials of a lost quantity of a product (пп. «г»
//! п. 198.5 ПКУ): a defect above the norms, a defect returned by the customer, a shortage of work
//! in progress. П. 189.1 takes the base «за товарами/послугами - виходячи з вартості їх придбання»,
//! and п. 198.5 charges only what was bought «з податком на додану вартість». So the base is the
//! purchases with VAT in the planned cost of the lost units, each at the rate of its purchase
//! ([`Composition`]).
//!
//! When the month of the output names no materials yet, the base is the materials of the planned
//! cost at the rate of the card of the product. A product without a planned cost takes the materials
//! of its specification ([`base_by_norms`]). The article of the own semi-finished products holds
//! their wages and overhead too, so it is unfolded by the specification down to what was bought. A
//! month whose return was filed before the rule keeps the whole article.

use module_sdk_ledger::core_catalogs::ItemKind;
use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::kinds::{ExpenseItem, Item};
use module_sdk_ledger::posting::memo::CallMemo;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::vat::compensated::{ByRate, PRODUCT_BASE_BY_PURCHASES, loss_by_rate};
use module_sdk_ledger::vat::{VatRate, VatRates, item_rate_of};

use super::composition::{purchased_by_norms, purchased_in};
use crate::model::articles::{Attrs, CostArticle};
use crate::model::catalogs::prod_bom;
use crate::model::plan::planned;

/// The base of the liabilities on `qty` lost units of a product without a planned cost: the
/// materials of its specification at the price of the month's requisitions. `None` when there is no
/// specification, or a material of it was not issued into the product.
pub(crate) fn base_by_norms(
    ctx: &dyn PostingReads,
    org: &Id,
    product: Ref<Item>,
    qty: Qty,
    date: Date,
) -> Result<Option<LossBase>> {
    let _memo = CallMemo::enter(ctx);
    if !module_sdk_ledger::rule_start::acts_on(ctx, org, &PRODUCT_BASE_BY_PURCHASES, date)? {
        return Ok(None);
    }
    let spec = prod_bom::spec_for(ctx, org, product, date)?;
    let Some(spec) = spec.filter(|spec| !spec.materials.is_empty()) else {
        return Ok(None);
    };
    let purchases = purchased_by_norms(ctx, org, &spec, qty, date)?;
    Ok(purchases.map(|purchases| LossBase {
        by_rate: loss_by_rate(purchases),
        gaps: Gaps::default(),
    }))
}

/// A lost quantity of a product.
pub(crate) struct Loss<'a> {
    pub org: &'a Id,
    pub date: Date,
    pub product: Ref<Item>,
    /// The planned cost of the lost quantity by article.
    pub amounts: &'a [(Ref<ExpenseItem>, Amount)],
    /// The base the accountant entered instead of the calculated one.
    pub stated: Option<Amount>,
}

/// The base of the liabilities on a loss.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LossBase {
    /// The purchases by the rate of the liabilities.
    pub by_rate: ByRate,
    /// How the calculation departs from the purchases, for the notices.
    pub gaps: Gaps,
}

/// What the calculation of the base did not know.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Gaps {
    /// The base is that of the planned cost: nothing says what was bought without VAT.
    pub by_plan: bool,
    /// The own semi-finished products that the specification does not name, taken whole.
    pub semis_whole: Amount,
}

/// The base of the liabilities on `loss`.
pub(crate) fn loss_base(ctx: &dyn PostingReads, loss: &Loss<'_>) -> Result<LossBase> {
    // One pass: the composition of a semi-finished product once, however often it was issued.
    let _memo = CallMemo::enter(ctx);
    let mut calculated = calculated(ctx, loss)?;
    calculated.by_rate = loss_by_rate(calculated.by_rate);
    let Some(stated) = loss.stated else {
        return Ok(calculated);
    };
    Ok(LossBase {
        by_rate: divided(ctx, loss, stated, &calculated.by_rate)?,
        gaps: Gaps::default(),
    })
}

fn calculated(ctx: &dyn PostingReads, loss: &Loss<'_>) -> Result<LossBase> {
    let by_purchases = module_sdk_ledger::rule_start::acts_on(
        ctx,
        loss.org,
        &PRODUCT_BASE_BY_PURCHASES,
        loss.date,
    )?;
    if by_purchases
        && let Some(by_rate) =
            purchased_in(ctx, loss.org, loss.product, loss.date, &[], loss.amounts)?
    {
        return Ok(LossBase {
            by_rate,
            gaps: Gaps::default(),
        });
    }
    let (base, semis_whole) = if by_purchases {
        materials_of_plan(ctx, loss)?
    } else {
        (articles_of_plan(ctx, loss)?, Amount::ZERO)
    };
    Ok(LossBase {
        by_rate: ByRate::from([(card_rate(ctx, loss)?, base)]),
        gaps: Gaps {
            by_plan: true,
            semis_whole,
        },
    })
}

/// The stated base in the proportion of the calculated one, at the rate of the card of the product
/// when nothing was calculated.
fn divided(
    ctx: &dyn PostingReads,
    loss: &Loss<'_>,
    stated: Amount,
    calculated: &ByRate,
) -> Result<ByRate> {
    let taken: Vec<_> = calculated.iter().filter(|(_, a)| a.is_positive()).collect();
    if taken.is_empty() {
        return Ok(ByRate::from([(card_rate(ctx, loss)?, stated)]));
    }
    let weights: Vec<_> = taken.iter().map(|(_, a)| a.decimal()).collect();
    let shares = Amount::allocate(stated, &weights)?;
    Ok(taken.iter().map(|(rate, _)| **rate).zip(shares).collect())
}

/// The rate of the card of the product (the basic rate of the date if it has none).
fn card_rate(ctx: &dyn PostingReads, loss: &Loss<'_>) -> Result<VatRate> {
    let rates = VatRates::on(ctx, loss.date)?;
    item_rate_of(ctx, loss.product, &rates)
}

/// The articles of materials and of own semi-finished products in the planned cost of the loss, as the
/// return filed before [`PRODUCT_BASE_BY_PURCHASES`] took them.
fn articles_of_plan(ctx: &dyn PostingReads, loss: &Loss<'_>) -> Result<Amount> {
    let mut attrs = Attrs::new(ctx);
    let mut base = Amount::ZERO;
    for (article, amount) in loss.amounts {
        if attrs
            .of(Some(&article.to_string()))?
            .cost_article
            .is_material()
        {
            base += *amount;
        }
    }
    Ok(base)
}

/// The materials in the planned cost of the loss, and the part of them that is own semi-finished
/// products taken whole, because the specification does not say what they are made of.
fn materials_of_plan(ctx: &dyn PostingReads, loss: &Loss<'_>) -> Result<(Amount, Amount)> {
    let plans = Plans {
        ctx,
        org: loss.org,
        date: loss.date,
    };
    let mut attrs = Attrs::new(ctx);
    let (mut base, mut whole) = (Amount::ZERO, Amount::ZERO);
    for (article, amount) in loss.amounts {
        let kind = attrs.of(Some(&article.to_string()))?.cost_article;
        if kind == CostArticle::SemisOwn {
            match plans.materials_of_semis(loss.product, &[])? {
                // 1 620,96 × 290,2316 / 324,1916 = 1 451,16
                Some(share) => base += (Exact::from(*amount) * share).round(Rounding::Kopeck),
                None => {
                    base += *amount;
                    whole += *amount;
                }
            }
        } else if kind.is_material() {
            base += *amount;
        }
    }
    Ok((base, whole))
}

/// The planned costs and the specifications of an organization on a date.
struct Plans<'a> {
    ctx: &'a dyn PostingReads,
    org: &'a Id,
    date: Date,
}

impl Plans<'_> {
    /// The share of the materials in the own semi-finished products of the specification of
    /// `product`, by their planned costs. `None` when the specification names none, one of them has
    /// no planned cost, or a semi-finished product goes into itself (`path`).
    fn materials_of_semis(&self, product: Ref<Item>, path: &[Id]) -> Result<Option<Exact>> {
        let Some(spec) = prod_bom::spec_for(self.ctx, self.org, product, self.date)? else {
            return Ok(None);
        };
        let path = [path, &[product.id()]].concat();
        let (mut cost, mut materials) = (Exact::ZERO, Exact::ZERO);
        for row in &spec.materials {
            if !self.is_own_semi(row)? {
                continue;
            }
            let Some(plan) = planned(self.ctx, self.org, row.item, self.date)? else {
                return Ok(None);
            };
            if path.contains(&row.item.id()) {
                return Ok(None);
            }
            let Some(unit) = self.unit_materials(row.item, &plan, &path)? else {
                return Ok(None);
            };
            let qty = Exact::from(row.qty);
            cost += qty * Exact::from(plan.unit_cost());
            materials += qty * unit;
        }
        Ok(materials.checked_div(cost))
    }

    /// The materials in the planned cost of one unit of a semi-finished product.
    fn unit_materials(
        &self,
        semi: Ref<Item>,
        plan: &crate::model::plan::Plan,
        path: &[Id],
    ) -> Result<Option<Exact>> {
        let mut attrs = Attrs::new(self.ctx);
        let mut sum = Exact::ZERO;
        for line in &plan.lines {
            let kind = attrs.of(Some(&line.article.to_string()))?.cost_article;
            let amount = Exact::from(line.amount);
            if kind == CostArticle::SemisOwn {
                let Some(share) = self.materials_of_semis(semi, path)? else {
                    return Ok(None);
                };
                sum += amount * share;
            } else if kind.is_material() {
                sum += amount;
            }
        }
        Ok(Some(sum))
    }

    /// Whether a row of a specification costs the article of the own semi-finished products: the
    /// article of the row, or the default one of the item.
    fn is_own_semi(&self, row: &prod_bom::BomMaterial) -> Result<bool> {
        if let Some(article) = row.expense_item {
            let kind = Attrs::new(self.ctx)
                .of(Some(&article.to_string()))?
                .cost_article;
            return Ok(kind == CostArticle::SemisOwn);
        }
        let card = self.ctx.catalog_item(&row.item.id())?;
        Ok(ItemKind::of(&card)? == ItemKind::Semi)
    }
}
