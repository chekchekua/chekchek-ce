//! The in-memory ledger of one division while a level step works on it (23 by product and article),
//! the order of the steps A, B, C, and step **A**: direct costs on 23 without a product are
//! allocated to the month's products by the direct base of the division (Дт 23
//! [article, division, product] Кт 23 [article, division, —]), keeping the article.

use crate::rules::notices::ProductionNotice;
use module_sdk_ledger::notice::Notice;
use std::collections::BTreeMap;

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kinds::{Division as DivisionKind, ExpenseItem, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;

use super::actual_cost::ByArticle;
use super::cost_objects::ObjectCosts;
use super::materials_at_plan::MaterialsAtPlan;
use super::rows23::{Credits, credit23_by_rows};
use crate::closing::production_defects::excess_account;
use crate::closing::{Articles, link_card_23, money};
use crate::documents::allocation_base_input::BasePurpose;
use crate::domain::calc::{Sub, shares};
use crate::model::articles::{Attrs, CostArticle};
use crate::model::divisions::{DirectBase, DivisionSettings};
use crate::queries::beyond_basic::part_of_pool;
use crate::queries::month_data::MonthData;
use module_sdk_ledger::acc;

/// The in-memory ledger of one division while the step works on it.
pub(super) struct Division<'a> {
    pub(super) data: &'a MonthData,
    pub(super) d: &'a Sub,
    pub(super) s: &'a DivisionSettings,
    /// Balance of 23 by (product, article).
    pub(super) bal: BTreeMap<(Sub, Sub), Amount>,
    /// The month's debit turnover by (product, article), including this step's allocations.
    pub(super) debit: BTreeMap<(Sub, Sub), Amount>,
    /// The wages in `debit` beyond the basic wage.
    beyond_basic: BTreeMap<(Sub, Sub), Amount>,
    /// The losses within the norms on 24 put into the costs of the products before the write-off of 24.
    pub(super) assumed: BTreeMap<Sub, Amount>,
    /// The materials of the WIP at the planned and at the actual price.
    pub(super) at_plan: MaterialsAtPlan,
    pub(super) chart: Option<Chart>,
}

impl<'a> Division<'a> {
    pub(super) fn new(data: &'a MonthData, d: &'a Sub, s: &'a DivisionSettings) -> Self {
        let mut bal = BTreeMap::new();
        let mut debit = BTreeMap::new();
        for ((div, p, e), a) in &data.ledger.bal23 {
            if div == d && !a.is_zero() {
                *bal.entry((p.clone(), e.clone())).or_default() += *a;
            }
        }
        for ((div, p, e), a) in &data.ledger.debit23 {
            if div == d && !a.is_zero() {
                *debit.entry((p.clone(), e.clone())).or_default() += *a;
            }
        }
        let beyond_basic = (data.beyond_basic.by_key())
            .filter(|((div, _, _), _)| div == d)
            .map(|((_, p, e), a)| ((p.clone(), e.clone()), a))
            .collect();
        Division {
            data,
            d,
            s,
            bal,
            debit,
            beyond_basic,
            assumed: BTreeMap::new(),
            at_plan: MaterialsAtPlan::default(),
            chart: None,
        }
    }

    pub(super) fn name(&self) -> &str {
        &self.s.name
    }

    pub(super) fn subs23(&self, article: &Sub, product: &Sub) -> Vec<(&'static str, String)> {
        let mut v = Vec::new();
        if let Some(a) = article {
            v.push((ExpenseItem::CODE, a.clone()));
        }
        if let Some(d) = self.d {
            v.push((DivisionKind::CODE, d.clone()));
        }
        if let Some(p) = product {
            v.push((Item::CODE, p.clone()));
        }
        v
    }

    pub(super) fn chart(&mut self, ctx: &ReadCtx<'_>) -> Result<Chart> {
        if let Some(chart) = &self.chart {
            return Ok(chart.clone());
        }
        let chart = ctx.chart()?;
        self.chart = Some(chart.clone());
        Ok(chart)
    }

    pub(super) fn move23(&mut self, product: &Sub, article: &Sub, amount: Amount, debit: bool) {
        *self
            .bal
            .entry((product.clone(), article.clone()))
            .or_default() += amount;
        if debit {
            *self
                .debit
                .entry((product.clone(), article.clone()))
                .or_default() += amount;
        }
    }

    pub(super) fn run(
        &mut self,
        ctx: &ReadCtx<'_>,
        articles: &Articles,
        attrs: &mut Attrs<'_, '_>,
        objects: &mut ObjectCosts,
        out: &mut StepOutcome,
    ) -> Result<()> {
        objects.assign_to_only_object(self.data, self.d)?;
        objects.settle_credits(self.data, self.d)?;

        let development = objects.hold_development(self.data, self.d);
        let allocated_from = out.movements.gl.len();
        self.step_a(ctx, attrs, &development, out)?;
        self.served_by_final_base(ctx, articles, attrs, out)?;
        self.step_b(ctx, articles, attrs, out)?;

        let allocated = out.movements.gl.split_off(allocated_from);
        let by_rows = credit23_by_rows(self.data, objects, Credits::WithoutProduct, allocated)?;
        let placed = objects.place(self.data, attrs, by_rows)?;
        out.movements.gl.extend(placed);

        self.step_c(ctx, articles, attrs, objects, out)
    }

    /// The materials marked «понад норму» in the requisitions leave the costs of their product
    /// before anything is allocated or valued: Дт 901 (903 — a division of services) Кт 23
    /// [article, division, product] (НП(С)БО 16 п. 11). They are no part of the direct costs the
    /// overhead is distributed by either (unverified: the standard does not name the base).
    pub(super) fn above_norm_to_sales(
        &mut self,
        ctx: &ReadCtx<'_>,
        objects: &mut ObjectCosts,
        out: &mut StepOutcome,
    ) -> Result<()> {
        let data = self.data;
        for ((division, product, article), side, amount) in data.above_norm() {
            if division != self.d {
                continue;
            }
            let chart = self.chart(ctx)?;
            let name = product
                .as_deref()
                .map(|p| ctx.names().get(p))
                // saturate: a key without a product shows blank
                .unwrap_or_default();
            let mut entry = GlEntry::between(
                excess_account(data, self.s),
                acc::PRODUCTION.account(),
                amount,
            )
            .cr_by_kind(
                &chart,
                crate::domain::calc::sub_ids(&self.subs23(article, product))?,
            )
            .content(format!(
                "Матеріали понад норму «{name}» — до собівартості реалізації"
            ));
            if let Some(p) = product {
                entry = entry.dr_subs([p.clone()]);
            }
            // The costs of a cost object stay its costs on both sides.
            if let Some(side) = side {
                let debit = side.with_sub(entry.dr_sub.clone());
                entry = entry.dr_carried(&debit).cr_carried(side);
                objects.credit(data, &entry);
            }
            out.movements.entry(entry);
            self.move23(product, article, -amount, true);
        }
        Ok(())
    }

    /// The debit turnover of a product, summed over the articles whose costing article matches.
    pub(super) fn debit_of(
        &self,
        product: &str,
        attrs: &mut Attrs<'_, '_>,
        pred: impl Fn(CostArticle) -> bool,
    ) -> Result<Exact> {
        let mut sum = Exact::ZERO;
        for ((p, e), a) in &self.debit {
            if p.as_deref() == Some(product) && pred(attrs.of(e.as_deref())?.cost_article) {
                sum += a.exact();
            }
        }
        Ok(sum)
    }

    /// The basic wage of a product (Інструкція зі статистики заробітної плати № 5 п. 2.1), its part of
    /// the wages without a product included: the base «Основна заробітна плата».
    pub(super) fn basic_wage_of(&self, product: &str, attrs: &mut Attrs<'_, '_>) -> Result<Exact> {
        let is_wage = |article| article == CostArticle::Wages;
        let mut wage = self.debit_of(product, attrs, is_wage)?;
        for ((p, article), beyond) in &self.beyond_basic {
            if p.as_deref() == Some(product) && is_wage(attrs.of(article.as_deref())?.cost_article)
            {
                wage -= beyond.exact();
            }
        }
        Ok(wage)
    }

    /// The products that receive a cost without a product: the month's output, otherwise the
    /// products with costs in the month. The works in progress of a cost object (a contract, an
    /// order) take their part beside the output: the overhead goes «на кожен об'єкт витрат» by the
    /// base (НП(С)БО 16 п. 16).
    pub(super) fn recipients(&self) -> Vec<String> {
        let mut out = self.data.output_products(self.d);
        if !out.is_empty() {
            let by_objects = self.data.products_by_objects(self.d);
            out.extend(
                by_objects
                    .into_iter()
                    .filter(|p| !out.contains(p))
                    .collect::<Vec<_>>(),
            );
            return out;
        }
        let mut v: Vec<String> = Vec::new();
        for ((p, _), a) in &self.debit {
            if let Some(p) = p
                && !a.is_zero()
                && !v.contains(p)
            {
                v.push(p.clone());
            }
        }
        v
    }

    pub(super) fn step_a(
        &mut self,
        ctx: &ReadCtx<'_>,
        attrs: &mut Attrs<'_, '_>,
        development: &ByArticle,
        out: &mut StepOutcome,
    ) -> Result<()> {
        // The costs of a development become an asset: the products take none of them.
        let left_of = |article: &Sub, amount: Amount| {
            let kept: Amount = development.get(article).copied().into_iter().sum();
            amount - kept
        };
        let unassigned: Vec<(Sub, Amount)> = self
            .bal
            .iter()
            .filter(|((p, _), _)| p.is_none())
            .map(|((_, e), a)| (e.clone(), left_of(e, *a)))
            .filter(|(_, a)| !a.is_zero())
            .collect();
        if unassigned.is_empty() {
            return Ok(());
        }
        let recipients = self.recipients();
        let mut weights: Vec<Exact> = Vec::new();
        let mut base = self.s.direct_base;
        for p in &recipients {
            weights.push(self.direct_weight(base, p, attrs)?);
        }
        if weights.iter().sum::<Exact>().is_zero() && base != DirectBase::OutputQty {
            base = DirectBase::OutputQty;
            weights = recipients
                .iter()
                .map(|p| Exact::from(self.data.output_qty(self.d, p)))
                .collect();
        }
        let total: Amount = unassigned.iter().map(|(_, a)| *a).sum();
        if recipients.is_empty() || weights.iter().sum::<Exact>().is_zero() {
            out.diagnostics.push(
                Diagnostic::from(Notice::new(ProductionNotice::DirectUnassignedWip, format!(
                        "{}: прямі витрати без продукту {} залишено в незавершеному виробництві",
                        self.name(),
                        money(total)
                    )).cause("У місяці немає випуску і витрат на конкретні продукти, тож немає бази розподілу").link(link_card_23(&self.data.org, self.data.period, self.d)?)),
            );
            return Ok(());
        }
        let chart = self.chart(ctx)?;
        let names = ctx.names();
        let base_label = match base {
            DirectBase::DirectMaterials => "прямі матеріальні витрати",
            DirectBase::OutputQty => "кількість випуску",
            DirectBase::PlannedCost => "планова собівартість випуску",
            DirectBase::Manual => "ручна база",
        };
        for (article, amount) in unassigned {
            let Some(parts) = shares(amount, &weights)? else {
                continue;
            };
            let pool = (None, article.clone());
            let beyond_pool = self.beyond_basic.get(&pool).copied();
            for (p, share) in recipients.iter().zip(parts) {
                if share.is_zero() {
                    continue;
                }
                let product = Some(p.clone());
                out.movements.entry(
                    GlEntry::between(acc::PRODUCTION.account(), acc::PRODUCTION.account(), share)
                        .dr_by_kind(
                            &chart,
                            crate::domain::calc::sub_ids(&self.subs23(&article, &product))?,
                        )
                        .cr_by_kind(
                            &chart,
                            crate::domain::calc::sub_ids(&self.subs23(&article, &None))?,
                        )
                        // The direct costs of the division to its products: a turnover of 23.
                        .internal_turnover()
                        .content(format!(
                            "Розподіл прямих витрат підрозділу на «{}» (база: {base_label})",
                            names.get(p)
                        )),
                );
                self.move23(&product, &article, share, true);
                self.move23(&None, &article, -share, false);
                if let Some(beyond_pool) = beyond_pool {
                    let of_product = self.beyond_basic.entry((product, article.clone()));
                    *of_product.or_default() += part_of_pool(beyond_pool, share, amount);
                }
            }
        }
        Ok(())
    }

    fn direct_weight(
        &self,
        base: DirectBase,
        product: &str,
        attrs: &mut Attrs<'_, '_>,
    ) -> Result<Exact> {
        Ok(match base {
            DirectBase::DirectMaterials => {
                self.debit_of(product, attrs, CostArticle::is_material)?
            }
            DirectBase::OutputQty => Exact::from(self.data.output_qty(self.d, product)),
            DirectBase::PlannedCost => self.data.output_planned(self.d, product).exact(),
            DirectBase::Manual => {
                self.data
                    .base(self.d, &Some(product.to_string()), BasePurpose::Direct)
            }
        })
    }
}
